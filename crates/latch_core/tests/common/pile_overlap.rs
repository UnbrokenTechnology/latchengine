//! How far grains sink into each other in a pile over time.

use super::limits_scene::free_step;
use super::sand_scene::{states_by_entity, Sand};
use latch_core::collision::{measure_penetration, SphereParams, RegionResolver, ResolverConfig};
use latch_core::ecs::World;

/// Ticks at which `track_overlap` reports.
pub const MILESTONES: [usize; 3] = [100, 300, 1000];

/// Run `free_step` + resolver for 1,000 ticks and return the worst single
/// overlap so far (share of a diameter, sampled every 5 ticks) at each
/// milestone, and the number of grain pairs sharing one exact point at the end.
pub fn track_overlap(world: &mut World, params: SphereParams, config: ResolverConfig, gravity: i16) -> ([f64; 3], usize) {
    let mut resolver = RegionResolver::new(params, config);
    let (mut worst, mut out) = (0.0f64, [0.0; 3]);
    for tick in 1..=MILESTONES[2] {
        free_step(world, gravity);
        resolver.run::<Sand>(world).unwrap();
        world.swap_buffers();
        if tick % 5 == 0 {
            worst = worst.max(measure_penetration::<Sand>(world, params.diameter).unwrap().max);
        }
        if let Some(slot) = MILESTONES.iter().position(|&m| m == tick) {
            out[slot] = worst / f64::from(params.diameter);
        }
    }
    (out, coincident_pairs(world))
}

/// Pairs of grains at exactly the same position.
pub fn coincident_pairs(world: &World) -> usize {
    let mut points: Vec<(i32, i32, i32)> = states_by_entity(world).iter().map(|s| (s.1.x, s.1.y, s.1.z)).collect();
    points.sort_unstable();
    points.windows(2).filter(|w| w[0] == w[1]).count()
}

/// One report line: worst overlap at each milestone and coincident pairs.
pub fn format_overlap((worst, coincident): ([f64; 3], usize)) -> String {
    let parts: Vec<String> =
        MILESTONES.iter().zip(worst).map(|(t, w)| format!("t{t} {:5.1}%", 100.0 * w)).collect();
    format!("{}, coincident pairs {coincident}", parts.join("  "))
}
