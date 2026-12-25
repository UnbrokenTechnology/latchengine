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

use super::active::{Active, Tuning};
use super::body::Body;
use super::cell_order::sort_by_cell;
use super::gather::{gather_bodies, gather_links};
use super::light_body::Press;
use super::memory::{filled, OrderMemory, TickMemory};
use super::solver::{solve, PassState, Scene};
use super::tick::{at_rest, in_order, nothing_moves};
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
    /// Put the bodies in cell order.
    pub order_ns: u64,
    /// Copy the links, group them, free motion of the groups.
    pub links_ns: u64,
    /// The "is anything awake" scan before the pair search, and choosing
    /// and copying the bodies that are solved (see `active`).
    pub still_scan_ns: u64,
    /// Pair search: path boxes, grids, pair tests, lists.
    pub pairs_ns: u64,
    /// The whole solve as the engine runs it.
    pub solve_ns: u64,
    /// Waking of sleepers.
    pub wake_ns: u64,
    /// Final position, velocity and rest counter of every body.
    /// Times of the pair search and the solve are summed over the rounds
    /// if a tick is solved again with more bodies; the others are of the last.
    pub finish_ns: u64,
    /// Counting sleepers and woken bodies for `ResolverStats`.
    pub stats_ns: u64,
    /// Copy the results into the world's next buffer.
    pub write_back_ns: u64,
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
            + self.order_ns
            + self.links_ns
            + self.still_scan_ns
            + self.pairs_ns
            + self.solve_ns
            + self.wake_ns
            + self.finish_ns
            + self.stats_ns
            + self.write_back_ns
    }
}

/// The buffers `RegionResolver` keeps from tick to tick. `default()` before
/// every tick times a tick that has to ask for all its memory.
#[derive(Default)]
pub struct KeptMemory(TickMemory);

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
    memory: &mut KeptMemory,
) -> Result<(ResolverStats, TickProfile), ResolverError> {
    let mut profile = TickProfile::default();
    let mut clock = Instant::now();

    let TickMemory { bodies, archetypes, solve: buffers, solved, order, gathered_links, links } = &mut memory.0;
    let OrderMemory { part, sorted, place, member, curve, active: active_memory, rising, members, numbered, moved, relations, wake } = order;
    bodies.clear();
    archetypes.clear();
    gather_bodies::<G>(world, params, &[], bodies, archetypes)?;
    let owned = bodies.len();
    profile.gather_ns = lap(&mut clock);

    if bodies.len() > u32::MAX as usize {
        return Err(ResolverError::TooManyRows { rows: bodies.len() });
    }
    gathered_links.clear();
    gather_links(world, gathered_links)?;
    links.build(gathered_links, bodies, params, &mut buffers.links)?;
    profile.links_ns = lap(&mut clock);

    let margin = params.contact_margin.max(0) as u32;
    let still = nothing_moves(bodies);
    let mut active = if still { None } else { Active::choose(bodies, params, config, Tuning::default(), active_memory) };
    if active.is_none() && !still {
        // All bodies are solved: all are put in order.
        drop(active);
        profile.still_scan_ns += lap(&mut clock);
        sort_by_cell(bodies, owned, sorted, place, curve);
        if !links.is_empty() {
            links.renumber(|i| place[i as usize]);
        }
        profile.order_ns += lap(&mut clock);
        active = None;
    }
    // Whether `links` holds the numbers of the members in `numbered`.
    let mut again = false;
    let passes = config.iterations;
    // As `tick::solve_part`: the active set is solved, and solved again
    // wider if its check fails; the times of all rounds are added up.
    let stats = loop {
        if still {
            solved.clear();
            solved.extend(bodies[..owned].iter().map(at_rest));
            place.clear();
            place.extend(0..bodies.len() as u32);
            profile.finish_ns = lap(&mut clock);
            let asleep = solved.iter().filter(|m| is_asleep(m.rest, &params.sleep)).count();
            let stats = ResolverStats { grains: owned, asleep, ..ResolverStats::default() };
            profile.stats_ns = lap(&mut clock);
            break stats;
        }
        let mut owned_here = owned;
        if let Some(active) = &active {
            active.members(rising);
            owned_here = rising.partition_point(|&i| (i as usize) < owned);
            part.clear();
            part.extend(rising.iter().map(|&i| bodies[i as usize]));
            profile.still_scan_ns += lap(&mut clock);
            sort_by_cell(part, owned_here, sorted, place, curve);
            in_order(rising, place, members);
            profile.order_ns += lap(&mut clock);
            if !links.is_empty() {
                let member = filled(member, bodies.len(), u32::MAX);
                for (k, &i) in members.iter().enumerate() {
                    member[i as usize] = k as u32;
                }
                links.renumber(|i| member[if again { numbered[i as usize] } else { i } as usize]);
            }
        }
        let solving: &[Body] = if active.is_some() { part } else { bodies };
        profile.still_scan_ns += lap(&mut clock);

        relations.find(solving, links, margin);
        profile.pairs_ns += lap(&mut clock);

        let scene = Scene { bodies: solving, relations, links, params };
        if split {
            let mut timed = |passes: usize, reach: usize| {
                let start = Instant::now();
                let state = solve(scene, passes, reach, buffers);
                std::hint::black_box(&state);
                start.elapsed().as_nanos() as u64
            };
            let setup = timed(0, 0);
            let estimate = timed(0, config.impact_reach);
            let two = timed(passes.min(2), config.impact_reach);
            profile.solve_setup_ns = setup;
            profile.solve_estimate_ns = estimate.saturating_sub(setup);
            profile.solve_first_last_ns = two.saturating_sub(estimate);
            clock = Instant::now();
            solve(scene, passes, config.impact_reach, buffers);
            let full = lap(&mut clock);
            profile.solve_middle_ns = full.saturating_sub(two);
            clock = Instant::now();
        }
        let state = solve(scene, passes, config.impact_reach, buffers);
        profile.solve_ns += lap(&mut clock);

        if let Some(active) = &mut active {
            if active.widen(members, |k| state.last[k].struck) {
                std::mem::swap(numbered, members);
                again = true;
                continue;
            }
        }
        let woken = find_woken(solving, relations, &state, params, passes, wake);
        profile.wake_ns = lap(&mut clock);

        let finished = (0..owned_here).into_par_iter().map(|i| state.finish(i, scene, woken[i]));
        match &active {
            None => finished.collect_into_vec(solved),
            Some(_) => {
                finished.collect_into_vec(moved);
                solved.clear();
                solved.extend(bodies[..owned].iter().map(at_rest));
                place.clear();
                place.extend(0..bodies.len() as u32);
                for (&i, &moved) in members.iter().zip(&*moved) {
                    solved[i as usize] = moved;
                }
            }
        }
        profile.finish_ns = lap(&mut clock);

        let stats = ResolverStats {
            grains: owned,
            contacts: relations.pair_count(),
            asleep: solved.iter().filter(|m| is_asleep(m.rest, &params.sleep)).count(),
            woken: woken[..owned_here].iter().filter(|&&w| w != Wake::None).count(),
            ..ResolverStats::default()
        };
        profile.stats_ns = lap(&mut clock);
        profile.pairs = relations.pair_count();
        break stats;
    };

    for &(archetype, first) in archetypes.iter() {
        let Some(storage) = world.storage_mut(archetype) else {
            continue;
        };
        let rows = storage.entity_count();
        write_back::<G>(storage, solved, &place[first..first + rows], config.writeback_tile_rows)?;
    }
    profile.write_back_ns = lap(&mut clock);

    profile.bodies = bodies.len();
    profile.moving = bodies.iter().filter(|b| !b.is_still()).count();
    profile.still = still;
    Ok((stats, profile))
}
