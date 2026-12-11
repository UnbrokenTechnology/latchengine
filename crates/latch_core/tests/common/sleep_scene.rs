//! A settled, sleeping pile and what happens when its floor goes.

use super::limits_scene::params_for;
use super::sand_scene::{spawn_jittered, states_by_entity, world_with_rows_per_page, DIAMETER};
use super::sim_tick::run_tick;
use latch_core::collision::{RegionResolver, ResolverConfig, ResolverStats};
use latch_core::ecs::World;

/// A jittered pile `cols × cols` wide and `layers` deep, settled for
/// `ticks` ticks. Returns the world, its resolver and the last tick's stats.
pub fn settled_pile(cols: usize, layers: usize, ticks: usize, config: ResolverConfig) -> (World, RegionResolver, ResolverStats) {
    let mut world = world_with_rows_per_page(1 << 10);
    let half_width = spawn_jittered(&mut world, cols * cols * layers, cols, 300);
    let mut resolver = RegionResolver::new(params_for(DIAMETER, half_width), config);
    let mut stats = ResolverStats::default();
    for _ in 0..ticks {
        stats = run_tick(&mut world, &mut resolver);
    }
    (world, resolver, stats)
}

/// Lower the floor far below the pile, then run ticks until every grain is
/// below where it was when the floor went. Returns, per tick after the
/// removal, the number of grains still asleep and the number that have
/// moved down so far; stops after `limit` ticks.
pub fn remove_floor(world: &mut World, resolver: &mut RegionResolver, limit: usize) -> Vec<(usize, usize)> {
    let mut params = *resolver.params();
    params.walls.min[1] = -1_000 * DIAMETER;
    resolver.set_params(params);
    let before = states_by_entity(world);
    let mut moved = vec![false; before.len()];
    let mut out = Vec::new();
    for _ in 0..limit {
        let stats = run_tick(world, resolver);
        for (k, g) in states_by_entity(world).iter().enumerate() {
            moved[k] |= g.1.y < before[k].1.y;
        }
        let fell = moved.iter().filter(|&&m| m).count();
        out.push((stats.asleep, fell));
        if fell == before.len() {
            break;
        }
    }
    out
}
