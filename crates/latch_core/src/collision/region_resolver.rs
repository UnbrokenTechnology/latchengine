//! The collision system: snapshot, partition, solve regions, write back.

use super::grain_record::GrainRecord;
use super::grain_snapshot::snapshot_grains;
use super::grain_writeback::write_back;
use super::motion_bounds::MotionBounds;
use super::region_buffer::RegionBuffer;
use super::region_partition::RegionPartition;
use super::region_solve::RESTING_GRAVITY_STEPS;
use super::{GrainComponents, GrainMotion, ResolverConfig, ResolverError, ResolverStats, SphereParams};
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
        }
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
        failure.map_or(Ok(total), Err)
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
        self.partition.rebuild(&self.records, &self.config);
        self.bounds.rebuild(&self.partition, self.fast_speed());
        let stats = self.solve_regions();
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
        let (partition, bounds) = (&self.partition, &self.bounds);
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
                buffer.store(out, &params.walls);
                ResolverStats { grains: region.len(), regions: 1, contacts, halo_grains: halo, largest_region: region.len(), fast_grains: 0 }
            })
            .reduce(ResolverStats::default, |mut a, b| {
                a += b;
                a
            });
        stats.grains = partition.sorted().len();
        stats.fast_grains = bounds.fast().len();
        stats
    }
}
