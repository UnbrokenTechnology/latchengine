//! The collision system: snapshot, partition, solve regions, write back.

use super::grain_record::GrainRecord;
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
use super::{BoxWalls, DistanceLink, GrainComponents, GrainMotion, ResolverConfig, ResolverError, ResolverStats, SphereBody, SphereParams};
use crate::ecs::{ArchetypeStorage, Component, World};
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
    records: Vec<GrainRecord>,
    partition: RegionPartition,
    bounds: MotionBounds,
    solved: Vec<GrainMotion>,
    /// One scratch buffer per rayon worker, kept across ticks.
    buffers: Vec<Mutex<RegionBuffer>>,
    /// Sleeping grains disturbed this tick, by storage row.
    marks: WakeMarks,
    /// Boxes in which sleeping grains wake next tick.
    wake_boxes: Vec<BoxWalls>,
}

impl RegionResolver {
    pub fn new(params: SphereParams, config: ResolverConfig) -> Self {
        Self {
            params,
            config,
            records: Vec::new(),
            partition: RegionPartition::default(),
            bounds: MotionBounds::default(),
            solved: Vec::new(),
            buffers: Vec::new(),
            marks: WakeMarks::default(),
            wake_boxes: Vec::new(),
        }
    }

    /// Change the model between ticks. Sleeping grains within reach of a
    /// wall face that moved wake next tick (they may have rested on it),
    /// and so do the grains resting on them.
    pub fn set_params(&mut self, params: SphereParams) {
        let reach = self.params.diameter.saturating_add(self.params.contact_margin.max(0));
        self.wake_boxes.extend(changed_wall_boxes(&self.params.walls, &params.walls, reach));
        self.params = params;
    }

    /// Wake every sleeping grain whose centre is in `area` next tick, and the
    /// grains resting on them. Call it when something the resolver does not
    /// see changes there (a grain despawned, a body moved).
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

    /// One tick over the world.
    pub fn run<G: GrainComponents>(&mut self, world: &mut World) -> Result<ResolverStats, ResolverError> {
        if self.params.diameter <= 0 {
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
        let components = [<G::Position as Component>::id(), <G::Velocity as Component>::id()];
        let mut total = ResolverStats::default();
        let mut failure = None;
        world.for_each(&components, |storage| {
            if failure.is_some() {
                return;
            }
            match self.run_archetype::<G>(storage) {
                Ok(stats) => total += stats,
                Err(err) => failure = Some(err),
            }
        });
        self.wake_boxes.clear();
        failure.map_or(Ok(total), Err)
    }

    /// One tick over the world next to `copies`: grains other servers own,
    /// as of the start of this tick. They push and are pushed like any
    /// other, but only `world` is written. With every grain up to
    /// [`copy_distance`](Self::copy_distance) from `world`'s grains copied,
    /// `world` ends up with the same bits as if one server held everything.
    /// Needs `ResolverConfig::order_free`.
    pub fn run_with_copies<G: GrainComponents>(&mut self, world: &mut World, copies: &World) -> Result<ResolverStats, ResolverError> {
        if self.params.diameter <= 0 {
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
    /// radii, the margin and both steps apart.
    ///
    /// Spheres joined by links count as one body: if one of them is that
    /// near, copy all of them, the links, and whatever is within the rest of
    /// the distance of any of them.
    pub fn copy_distance(&self, largest: u32, max_step: u32) -> u64 {
        let touching = u64::from(largest) + self.params.contact_margin.max(0) as u64;
        self.config.iterations as u64 * (touching + 2 * u64::from(max_step))
    }

    fn run_order_free<G: GrainComponents>(&mut self, world: &mut World, copies: Option<&World>) -> Result<ResolverStats, ResolverError> {
        let tick = OrderFreeTick { params: &self.params, config: &self.config, wake_boxes: &self.wake_boxes };
        let stats = tick.run::<G>(world, copies);
        self.wake_boxes.clear();
        stats
    }

    fn run_archetype<G: GrainComponents>(
        &mut self,
        storage: &mut ArchetypeStorage,
    ) -> Result<ResolverStats, ResolverError> {
        let rows = storage.entity_count();
        if rows > u32::MAX as usize {
            return Err(ResolverError::TooManyRows { rows });
        }
        if rows == 0 {
            return Ok(ResolverStats::default());
        }
        snapshot_grains::<G>(storage, &self.params, &mut self.records)?;
        let boxed = wake_in_boxes(&mut self.records, &self.wake_boxes, self.params.gravity);
        self.partition.rebuild(&self.records, &self.config);
        let contact = i64::from(self.contact());
        let spread = propagate_wake(&mut self.partition, contact, self.params.gravity, self.params.diameter);
        self.bounds.rebuild(&self.partition, self.fast_speed());
        self.marks.reset(rows);
        let mut stats = self.solve_regions();
        stats.woken = boxed + spread + self.apply_wake_marks();
        write_back::<G>(storage, &self.solved, self.partition.slot_of_row(), self.config.writeback_tile_rows)?;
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
        (RESTING_GRAVITY_STEPS * g as f32) as u32
    }

    /// Path distance at which a pair is listed: diameter plus margin.
    fn contact(&self) -> u32 {
        (self.params.diameter as u32).saturating_add(self.params.contact_margin.max(0) as u32)
    }

    /// Solve every region into its own slice of `solved` (regions own
    /// disjoint, consecutive runs of the sorted grains).
    fn solve_regions(&mut self) -> ResolverStats {
        let workers = rayon::current_num_threads();
        self.buffers.resize_with(workers.max(self.buffers.len()), Default::default);
        let (contact, fast_speed, resting_speed) = (self.contact(), self.fast_speed(), self.resting_speed());
        let buffers = &self.buffers;
        let (partition, bounds, marks) = (&self.partition, &self.bounds, &self.marks);
        let (params, iterations) = (&self.params, self.config.iterations);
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

        let mut stats = jobs
            .into_par_iter()
            .map(|(region, out)| {
                // Scratch only (cleared per region), so which worker's buffer
                // is used cannot change the result.
                let worker = rayon::current_thread_index().unwrap_or(0) % buffers.len();
                let mut buffer = buffers[worker].lock().unwrap_or_else(|e| e.into_inner());
                let halo = buffer.load(partition, bounds, region, contact, params.diameter, resting_speed);
                let contacts = buffer.build_contacts(contact, params.diameter, fast_speed);
                buffer.solve(params, iterations);
                buffer.check_rest(params, marks);
                let asleep = buffer.store(out, &params.walls, &params.sleep);
                ResolverStats {
                    grains: region.len(),
                    regions: 1,
                    contacts,
                    halo_grains: halo,
                    largest_region: region.len(),
                    asleep,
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
