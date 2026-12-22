//! Where one order-free tick's time goes (feature `tick_profile`, off by
//! default; used by `examples/physics_bench`).
//!
//! `profiled_tick` runs the steps of `OrderFreeTick::run` in the same order
//! with a clock between them, and gives the same bits: the benchmark
//! compares its result with `RegionResolver::run` before it trusts a number.
//! Nothing here is called by the engine.
//!
//! The solve is one call (`solver::solve`) and pure, so its parts are told
//! apart by running it again on the same input with fewer passes:
//! `solve(0 passes, no estimate)` is the set-up, the difference to
//! `solve(0 passes)` the impact estimate, `solve(2 passes)` adds the first
//! and the last pass, and what the full solve costs beyond that is the
//! passes between them.

use super::body::Body;
use super::gather::{gather_bodies, gather_links};
use super::light_body::Press;
use super::link_groups::LinkGroups;
use super::relations::Relations;
use super::solver::{solve, PassState, Scene};
use super::wake::{find_woken, Wake};
use crate::collision::grain_writeback::write_back;
use crate::collision::rest_state::is_asleep;
use crate::collision::{
    GrainComponents, GrainMotion, ResolverConfig, ResolverError, ResolverStats, SphereParams,
};
use crate::ecs::World;
use rayon::prelude::*;
use std::time::Instant;

/// Bytes of the solver's per-body records: what is built from the world
/// every tick (`Body`), what every pass writes once per body (`PassState`),
/// what a light body leaves per contact (`Press`) and what goes back to the
/// world (`GrainMotion`).
pub const BODY_BYTES: usize = std::mem::size_of::<Body>();
pub const PASS_STATE_BYTES: usize = std::mem::size_of::<PassState>();
pub const PRESS_BYTES: usize = std::mem::size_of::<Press>();
pub const GRAIN_MOTION_BYTES: usize = std::mem::size_of::<GrainMotion>();

/// Nanoseconds per step of one tick, in the order they run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickProfile {
    pub bodies: usize,
    pub pairs: u64,
    /// Bodies that neither sleep nor are fixed.
    pub moving: usize,
    /// The world was asleep: no pair search.
    pub still: bool,
    /// Copy every sphere out of the world into a `Body`.
    pub gather_ns: u64,
    /// Copy the links, group them, free motion of the groups.
    pub links_ns: u64,
    /// The "is anything awake" scan before the pair search.
    pub still_scan_ns: u64,
    /// Pair search: path boxes, grid entries, sort, pair tests, lists.
    pub pairs_ns: u64,
    /// The whole solve as the engine runs it.
    pub solve_ns: u64,
    /// Waking of sleepers.
    pub wake_ns: u64,
    /// Final position, velocity and rest counter of every body.
    pub finish_ns: u64,
    /// Counting sleepers and woken bodies for `ResolverStats`.
    pub stats_ns: u64,
    /// Copy the results into the world's next buffer.
    pub write_back_ns: u64,
    /// Free the tick's vectors.
    pub drop_ns: u64,
    /// Parts of the solve (zero unless `split`): see the module text.
    pub solve_setup_ns: u64,
    pub solve_estimate_ns: u64,
    pub solve_first_last_ns: u64,
    pub solve_middle_ns: u64,
}

impl TickProfile {
    /// The steps the engine runs (without the extra solves of `split`).
    pub fn total_ns(&self) -> u64 {
        self.gather_ns
            + self.links_ns
            + self.still_scan_ns
            + self.pairs_ns
            + self.solve_ns
            + self.wake_ns
            + self.finish_ns
            + self.stats_ns
            + self.write_back_ns
            + self.drop_ns
    }
}

fn lap(clock: &mut Instant) -> u64 {
    let now = Instant::now();
    let spent = now.duration_since(*clock).as_nanos() as u64;
    *clock = now;
    spent
}

/// One order-free tick of `world` without border copies or wake boxes,
/// timed step by step. Call `World::swap_buffers` afterwards, as after
/// `RegionResolver::run`. With `split` the solve is run four more times to
/// tell its parts apart (their time is not in the other fields).
pub fn profiled_tick<G: GrainComponents>(
    world: &mut World,
    params: &SphereParams,
    config: &ResolverConfig,
    split: bool,
) -> Result<(ResolverStats, TickProfile), ResolverError> {
    let mut profile = TickProfile::default();
    let mut clock = Instant::now();

    let mut bodies = Vec::new();
    let archetypes = gather_bodies::<G>(world, params, &[], &mut bodies)?;
    let owned = bodies.len();
    profile.gather_ns = lap(&mut clock);

    let mut links = Vec::new();
    gather_links(world, &mut links)?;
    if bodies.len() > u32::MAX as usize {
        return Err(ResolverError::TooManyRows { rows: bodies.len() });
    }
    let links = LinkGroups::build(links, &mut bodies, params)?;
    profile.links_ns = lap(&mut clock);

    let margin = params.contact_margin.max(0) as u32;
    let waking = bodies.iter().any(|b| b.wakes_above);
    let still = !waking && bodies.iter().all(Body::is_still);
    profile.still_scan_ns = lap(&mut clock);

    let relations = if still {
        Relations::none(bodies.len())
    } else {
        Relations::find(&bodies, &links, margin)
    };
    profile.pairs_ns = lap(&mut clock);

    let scene = Scene {
        bodies: &bodies,
        relations: &relations,
        links: &links,
        params,
    };
    let passes = config.iterations;
    if split {
        let timed = |passes: usize, reach: usize| {
            let start = Instant::now();
            let state = solve(scene, &ResolverConfig { iterations: passes, impact_reach: reach, ..*config });
            let spent = start.elapsed().as_nanos() as u64;
            drop(state);
            spent
        };
        let setup = timed(0, 0);
        let estimate = timed(0, config.impact_reach);
        let two = timed(passes.min(2), config.impact_reach);
        profile.solve_setup_ns = setup;
        profile.solve_estimate_ns = estimate.saturating_sub(setup);
        profile.solve_first_last_ns = two.saturating_sub(estimate);
        clock = Instant::now();
        let state = solve(scene, config);
        let full = lap(&mut clock);
        drop(state);
        profile.solve_middle_ns = full.saturating_sub(two);
        clock = Instant::now();
    }
    let state = solve(scene, config);
    profile.solve_ns = lap(&mut clock);

    let woken = find_woken(&bodies, &relations, &state, params, passes);
    profile.wake_ns = lap(&mut clock);

    let solved: Vec<GrainMotion> = (0..owned)
        .into_par_iter()
        .map(|i| state.finish(i, scene, woken[i]))
        .collect();
    profile.finish_ns = lap(&mut clock);

    let stats = ResolverStats {
        grains: owned,
        contacts: relations.pair_count(),
        asleep: solved
            .iter()
            .filter(|m| is_asleep(m.rest, &params.sleep))
            .count(),
        woken: woken[..owned].iter().filter(|&&w| w != Wake::None).count(),
        ..ResolverStats::default()
    };
    profile.stats_ns = lap(&mut clock);

    for (archetype, first) in archetypes {
        let Some(storage) = world.storage_mut(archetype) else {
            continue;
        };
        let rows = storage.entity_count();
        let slot_of_row: Vec<u32> = (first as u32..(first + rows) as u32).collect();
        write_back::<G>(storage, &solved, &slot_of_row, config.writeback_tile_rows)?;
    }
    profile.write_back_ns = lap(&mut clock);

    profile.bodies = bodies.len();
    profile.pairs = relations.pair_count();
    profile.moving = bodies.iter().filter(|b| !b.is_still()).count();
    profile.still = still;
    clock = Instant::now();
    drop((state, woken, solved, relations, links, bodies));
    profile.drop_ns = lap(&mut clock);
    Ok((stats, profile))
}
