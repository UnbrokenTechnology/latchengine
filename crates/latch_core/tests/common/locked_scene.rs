//! Piles that sleep as one locked body, and measurements on them.

use super::limits_scene::params_for;
use super::sand_scene::{
    spawn_jittered, states_by_entity, world_with_rows_per_page, Pos, Sand, Vel, DIAMETER,
};
use super::sim_tick::run_tick;
use latch_core::collision::{measure_penetration, RegionResolver, ResolverConfig};
use latch_core::ecs::World;

/// The default regions with locked sleeping on.
pub fn locked_config() -> ResolverConfig {
    ResolverConfig {
        lock_sleeping: true,
        ..ResolverConfig::default()
    }
}

/// Small regions, so that even a small pile has many seams.
pub fn locked_small_regions() -> ResolverConfig {
    ResolverConfig {
        block_shift: 2,
        target_region_grains: 100,
        ..locked_config()
    }
}

/// A jittered pile, run until every grain sleeps (at most `limit` ticks).
pub fn sleeping_pile(
    cols: usize,
    layers: usize,
    config: ResolverConfig,
    limit: usize,
) -> (World, RegionResolver) {
    let grains = cols * cols * layers;
    let mut world = world_with_rows_per_page(1 << 9);
    let half_width = spawn_jittered(&mut world, grains, cols, 300);
    let mut resolver = RegionResolver::new(params_for(DIAMETER, half_width), config);
    for _ in 0..limit {
        if run_tick(&mut world, &mut resolver).asleep == grains {
            // Undisturbed for a few ticks more: nothing is about to wake.
            for _ in 0..3 {
                run_tick(&mut world, &mut resolver);
            }
            return (world, resolver);
        }
    }
    panic!("the pile is not fully asleep after {limit} ticks");
}

/// Lower the floor by `diameters`.
pub fn lower_floor(resolver: &mut RegionResolver, diameters: i32) {
    let mut params = *resolver.params();
    params.walls.min[1] -= diameters * DIAMETER;
    resolver.set_params(params);
}

/// Worst overlap, in percent of a diameter.
pub fn worst_overlap(world: &World) -> f64 {
    100.0 * measure_penetration::<Sand>(world, DIAMETER).unwrap().max / f64::from(DIAMETER)
}

/// Total kinetic energy (mass 1 per grain, units² per tick²).
pub fn kinetic_energy(world: &World) -> f64 {
    let square = |v: i16| f64::from(v) * f64::from(v);
    states_by_entity(world)
        .iter()
        .map(|g| 0.5 * (square(g.2.x) + square(g.2.y) + square(g.2.z)))
        .sum()
}

/// How far each grain moved between two states (same grains, same order).
pub fn moves(before: &[(u32, Pos, Vel)], after: &[(u32, Pos, Vel)]) -> Vec<[i32; 3]> {
    before
        .iter()
        .zip(after)
        .map(|(a, b)| [b.1.x - a.1.x, b.1.y - a.1.y, b.1.z - a.1.z])
        .collect()
}
