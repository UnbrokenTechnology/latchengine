//! The collision system: snapshot, partition, solve regions, write back.

use super::grain_record::GrainRecord;
use super::grain_rows::GrainRows;
use super::grain_snapshot::snapshot_grains;
use super::grain_writeback::write_back;
use super::motion_bounds::MotionBounds;
use super::order_free::OrderFreeTick;
use super::region_buffer::RegionBuffer;
use super::region_partition::RegionPartition;
use super::region_solve::RESTING_GRAVITY_STEPS;
use super::rest_state::{is_asleep, REST_WOKEN};
use super::wake_boxes::{changed_wall_boxes, wake_in_boxes};
use super::wake_marks::WakeMarks;
use super::wake_propagation::propagate_wake;
use super::grain_record::ASLEEP;
use super::grain_record::LANDING;
use super::locked_cruise::LockedCruise;
use super::locked_sleep::{locked_motion, LockedMotion, LockedSleep};
use super::{BoxWalls, DistanceLink, GrainComponents, GrainMotion, LockedCluster, ResolverConfig, ResolverError, ResolverStats, SphereBody, SphereParams};
use crate::ecs::{Component, World};
use rayon::prelude::*;
use std::sync::Mutex;

/// Moves every grain holding `G`'s components through one tick with swept
/// sphere contacts: velocity plus gravity, then contacts found along each
/// grain's path and resolved at the moment of impact.
///
/// Reads the current buffer (positions at the start of the tick) and writes
/// every row of the next buffer once (positions at the end); call
/// `World::swap_buffers` afterwards. Runs on the current rayon pool (wrap
/// the call in `ThreadPool::install` to choose the thread count); the result
/// is bit-identical for any thread count.
pub struct RegionResolver {
    params: SphereParams,
    config: ResolverConfig,
    rows: GrainRows,
    records: Vec<GrainRecord>,
    partition: RegionPartition,
    bounds: MotionBounds,
    solved: Vec<GrainMotion>,
    /// One scratch buffer per rayon worker, kept across ticks.
    buffers: Vec<Mutex<RegionBuffer>>,
    /// Sleeping grains disturbed this tick, by solver row.
    marks: WakeMarks,
    /// Boxes in which sleeping grains wake next tick.
    wake_boxes: Vec<BoxWalls>,
    locked: LockedSleep,
    cruise: LockedCruise,
    /// Locked clusters after the last tick, by ascending key.
    clusters: Vec<LockedCluster>,
    /// EXPERIMENT: a worker solved a region with floats while its CPU float
    /// mode was not the standard one.
    odd_float_mode: std::sync::atomic::AtomicBool,
}

impl RegionResolver {
    pub fn new(params: SphereParams, config: ResolverConfig) -> Self {
        Self {
            params,
            config,
            rows: GrainRows::default(),
            records: Vec::new(),
            partition: RegionPartition::default(),
            bounds: MotionBounds::default(),
            solved: Vec::new(),
            buffers: Vec::new(),
            marks: WakeMarks::default(),
            wake_boxes: Vec::new(),
            locked: LockedSleep::default(),
            cruise: LockedCruise::default(),
            clusters: Vec::new(),
            odd_float_mode: Default::default(),
        }
    }

    /// Change the model between ticks. Sleeping grains within reach of a
    /// wall face that moved wake next tick (they may have rested on it),
    /// and so do the grains resting on them.
    pub fn set_params(&mut self, params: SphereParams) {
        let reach = self.params.diameter.saturating_add(self.params.contact_margin.max(0));
        self.wake_boxes.extend(changed_wall_boxes(&self.params.walls, &params.walls, reach));
        if params != self.params {
            self.cruise.forget();
        }
        self.params = params;
    }

    /// The locked clusters after the last tick, by ascending key.
    /// Empty unless
    /// `ResolverConfig::lock_sleeping` is on. A cluster some of whose grains
    /// were woken during the tick may already be in pieces; they are told
    /// apart next tick.
    pub fn locked_clusters(&self) -> &[LockedCluster] {
        &self.clusters
    }

    /// Wake every sleeping grain whose centre is in `area` next tick, and the
    /// grains resting on them. Call it when something the resolver does not
    /// see changes there (a grain despawned, a body moved). Grains of a moving
    /// locked cluster are not woken: they rest on nothing.
    pub fn wake_box(&mut self, area: BoxWalls) {
        self.wake_boxes.push(area);
    }

    #[inline]
    pub fn params(&self) -> &SphereParams {
        &self.params
    }

    #[inline]
    pub fn config(&self) -> &ResolverConfig {
        &self.config
    }

    /// One tick over every grain with both components. Other components
    /// never separate grains into different contact groups. The region
    /// solver orders ties by Key, then entity id (also the fallback when
    /// no Key exists). Use stable keys to replay across spawn orders.
    pub fn run<G: GrainComponents>(&mut self, world: &mut World) -> Result<ResolverStats, ResolverError> {
        if !self.params.can_hold(self.params.diameter) {
            return Err(ResolverError::BadDiameter(self.params.diameter));
        }
        if self.config.order_free {
            return self.run_order_free::<G>(world, None);
        }
        for extra in [SphereBody::id(), DistanceLink::id()] {
            let holds_any = |&archetype: &_| world.storage(archetype).is_some_and(|s| !s.is_empty());
            if world.archetypes_with(extra).iter().any(holds_any) {
                return Err(ResolverError::BodiesNeedOrderFree);
            }
        }
        let result = self.run_regions::<G>(world);
        self.wake_boxes.clear();
        result
    }

    /// One tick over the world next to `copies`: grains other servers own,
    /// as of the start of this tick. They push and are pushed like any
    /// other, but only `world` is written. With every grain up to
    /// [`copy_distance`](Self::copy_distance) from `world`'s grains copied,
    /// `world` ends up with the same bits as if one server held everything.
    /// Needs `ResolverConfig::order_free`.
    pub fn run_with_copies<G: GrainComponents>(&mut self, world: &mut World, copies: &World) -> Result<ResolverStats, ResolverError> {
        if !self.params.can_hold(self.params.diameter) {
            return Err(ResolverError::BadDiameter(self.params.diameter));
        }
        if !self.config.order_free {
            return Err(ResolverError::CopiesNeedOrderFree);
        }
        self.run_order_free::<G>(world, Some(copies))
    }

    /// How far (centre to centre, in units) from its own spheres a server
    /// needs border copies in `order_free` mode, if no sphere is wider than
    /// `largest` and none moves farther than `max_step` in a tick: each pass
    /// reaches one neighbour, and two neighbours start at most their two
    /// radii, the margin and both steps apart. Allow three times the impact
    /// reach plus one for identifying strikes and exchanging estimates.
    ///
    /// Spheres joined by links count as one body: if one of them is that
    /// near, copy all of them, the links, and whatever is within the rest of
    /// the distance of any of them.
    pub fn copy_distance(&self, largest: u32, max_step: u32) -> u64 {
        let (passes, reach) = (self.config.iterations, self.config.impact_reach);
        if reach == 0 {
            return self.copy_distance_for_equal_masses(largest, max_step);
        }
        let hops = super::order_free::copy_hops(passes, reach);
        // Only strike recognition and the first edge of each of the
        // three fronts use swept paths. Later edges start within the margin.
        let swept = (passes as u64).saturating_add(4);
        self.distance_for_hops(largest, 0, hops).saturating_add(swept.saturating_mul(2 * u64::from(max_step)))
    }

    /// A tighter bound when every sphere on every server has the same mass.
    /// No contact then needs a joint impact estimate. The rule for copying
    /// linked groups in [`Self::copy_distance`] still applies.
    pub fn copy_distance_for_equal_masses(&self, largest: u32, max_step: u32) -> u64 {
        // Waking a sleeper beside a squeezed pair reads two edges.
        let waking = if self.params.sleep.ticks == 0 { 0 } else { 2 };
        self.distance_for_hops(largest, max_step, self.config.iterations.max(waking) as u64)
    }

    fn distance_for_hops(&self, largest: u32, max_step: u32, hops: u64) -> u64 {
        let touching = u64::from(largest) + self.params.contact_margin.max(0) as u64;
        hops.saturating_mul(touching + 2 * u64::from(max_step))
    }

    fn run_order_free<G: GrainComponents>(&mut self, world: &mut World, copies: Option<&World>) -> Result<ResolverStats, ResolverError> {
        let tick = OrderFreeTick { params: &self.params, config: &self.config, wake_boxes: &self.wake_boxes };
        let stats = tick.run::<G>(world, copies);
        self.wake_boxes.clear();
        stats
    }

    fn run_regions<G: GrainComponents>(&mut self, world: &mut World) -> Result<ResolverStats, ResolverError> {
        let unchanged = self.rows.refresh::<G>(world)?;
        let rows = self.rows.sources.len();
        if rows == 0 {
            self.clusters.clear();
            self.cruise.forget();
            return Ok(ResolverStats::default());
        }
        let lock = self.config.lock_sleeping && self.params.sleep.ticks > 0;
        if lock && unchanged && self.wake_boxes.is_empty() {
            let tile_rows = self.config.writeback_tile_rows;
            if let Some(falling) = self.cruise.run::<G>(world, &self.rows.layouts, &self.params, tile_rows, &mut self.clusters)? {
                let clusters = self.clusters.len();
                return Ok(ResolverStats { grains: rows, asleep: rows, clusters, falling, ..ResolverStats::default() });
            }
        }
        self.cruise.forget();
        snapshot_grains::<G>(world, &self.rows, &self.params, &mut self.records)?;
        let (motion, boxed) = if lock {
            self.partition.rebuild(&self.records, &self.config);
            let motion = self.locked.plan(&mut self.partition, &self.params);
            // After the plan: what falls as a block is not woken by a changed floor.
            let boxed = wake_in_boxes(self.partition.sorted_mut(), &self.wake_boxes, self.params.gravity);
            (motion, boxed)
        } else {
            let boxed = wake_in_boxes(&mut self.records, &self.wake_boxes, self.params.gravity);
            self.partition.rebuild(&self.records, &self.config);
            (LockedMotion::default(), boxed)
        };
        let contact = i64::from(self.contact());
        let spread = propagate_wake(&mut self.partition, contact, self.params.gravity, self.params.diameter);
        self.bounds.rebuild(&self.partition, self.fast_speed());
        self.marks.reset(rows);
        let mut stats = self.solve_regions(lock);
        if *self.odd_float_mode.get_mut() {
            // Nothing was written to the world: the tick did not happen.
            *self.odd_float_mode.get_mut() = false;
            return Err(ResolverError::FloatMode);
        }
        let marked = self.apply_wake_marks();
        stats.woken = boxed + spread + marked;
        self.rows.update_slots(self.partition.sorted());
        if lock {
            (stats.falling, stats.unlocked) = (motion.falling, motion.unlocked);
            self.clusters.clear();
            if self.partition.sorted().par_iter().any(|r| r.flags & ASLEEP != 0) {
                let found = self.locked.clusters(&self.partition, |row| self.rows.key(row));
                self.clusters.extend(found.iter().map(|(c, _)| *c));
                stats.clusters = found.len();
                if stats.asleep == rows && stats.woken == 0 && stats.grain_solves == 0 {
                    self.cruise.learn(&self.partition, &self.rows.slots, &self.locked, &found, &self.params);
                }
            }
        }
        for (id, range) in &self.rows.layouts {
            let storage = world.storage_mut(*id).expect("layout gathered this tick");
            write_back::<G>(storage, &self.solved, &self.rows.slots[range.clone()], self.config.writeback_tile_rows)?;
        }
        Ok(stats)
    }

    /// Speed above which a grain is handled as fast: the configured number
    /// of cells, but at most what keeps slow contacts within adjacent
    /// blocks (see `region_reach`).
    fn fast_speed(&self) -> u32 {
        let cell = self.params.diameter as u64;
        let side = cell << self.config.block_shift;
        let block_limit = side.saturating_sub(self.contact() as u64) / 2;
        (u64::from(self.config.fast_cells) * cell).min(block_limit).min(u64::from(u32::MAX)) as u32
    }

    /// Speed (units per tick, per axis) up to which a grain counts as resting.
    fn resting_speed(&self) -> u32 {
        let g = self.params.gravity.iter().map(|v| v.unsigned_abs() as u32).max().unwrap_or(0);
        RESTING_GRAVITY_STEPS * g
    }

    /// Path distance at which a pair is listed: diameter plus margin.
    fn contact(&self) -> u32 {
        (self.params.diameter as u32).saturating_add(self.params.contact_margin.max(0) as u32)
    }

    /// Solve every region into its own slice of `solved` (regions own
    /// disjoint, consecutive runs of the sorted grains). With `skip_asleep`, a
    /// region whose grains all sleep is written without being loaded.
    fn solve_regions(&mut self, skip_asleep: bool) -> ResolverStats {
        let workers = rayon::current_num_threads();
        self.buffers.resize_with(workers.max(self.buffers.len()), Default::default);
        let (contact, fast_speed, resting_speed) = (self.contact(), self.fast_speed(), self.resting_speed());
        let buffers = &self.buffers;
        let (partition, bounds, marks) = (&self.partition, &self.bounds, &self.marks);
        let (params, iterations, kernel) = (&self.params, self.config.iterations, self.config.kernel);
        // Every slot is overwritten by its region; only a length change needs filling.
        self.solved.resize(partition.sorted().len(), GrainMotion::default());

        let mut rest = self.solved.as_mut_slice();
        let mut jobs = Vec::with_capacity(partition.regions().len());
        for region in partition.regions() {
            let (out, tail) = rest.split_at_mut(region.len());
            jobs.push((region, out));
            rest = tail;
        }
        debug_assert!(rest.is_empty(), "regions must cover every grain");

        let odd_float_mode = &self.odd_float_mode;
        let mut stats = jobs
            .into_par_iter()
            .map(|(region, out)| {
                let records = &partition.sorted()[region.start..region.end];
                if skip_asleep && records.iter().all(|r| r.flags & ASLEEP != 0) {
                    let mut asleep = 0;
                    for (slot, record) in out.iter_mut().zip(records) {
                        *slot = locked_motion(record, &params.walls);
                        asleep += usize::from(record.flags & LANDING == 0);
                    }
                    let largest_region = region.len();
                    return ResolverStats { grains: region.len(), regions: 1, largest_region, asleep, ..ResolverStats::default() };
                }
                // Scratch only (cleared per region), so which worker's buffer
                // is used cannot change the result.
                let worker = rayon::current_thread_index().unwrap_or(0) % buffers.len();
                let mut buffer = buffers[worker].lock().unwrap_or_else(|e| e.into_inner());
                let halo = buffer.load(partition, bounds, region, contact, params.diameter, resting_speed);
                let contacts = buffer.build_contacts(contact, params.diameter, fast_speed);
                if kernel != super::Kernel::Fixed && !super::real::float_mode_is_standard() {
                    odd_float_mode.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                buffer.solve(params, iterations, kernel);
                buffer.check_rest(params, marks);
                let asleep = buffer.store(records, out, &params.walls, &params.sleep);
                ResolverStats {
                    grains: region.len(),
                    regions: 1,
                    contacts,
                    halo_grains: halo,
                    largest_region: region.len(),
                    asleep,
                    grain_solves: buffer.grain_solves,
                    ..ResolverStats::default()
                }
            })
            .reduce(ResolverStats::default, |mut a, b| {
                a += b;
                a
            });
        stats.grains = partition.sorted().len();
        stats.fast_grains = bounds.fast().len();
        stats
    }

    /// Sleeping grains an awake grain disturbed this tick stay where they
    /// are but wake next tick (and wake what rests on them). Returns how many.
    fn apply_wake_marks(&mut self) -> usize {
        let marks = &self.marks;
        let sleep = self.params.sleep;
        let mut woken = 0;
        for (record, motion) in self.partition.sorted().iter().zip(self.solved.iter_mut()) {
            if record.flags & ASLEEP != 0 && marks.is_marked(record.row) && is_asleep(motion.rest, &sleep) {
                motion.rest = REST_WOKEN;
                woken += 1;
            }
        }
        woken
    }
}
