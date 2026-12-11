//! One simulation tick as the tests and the benchmark run it.

use super::sand_scene::Sand;
use latch_core::collision::{RegionResolver, ResolverStats};
use latch_core::ecs::World;

/// The resolver moves every grain through the tick (gravity, swept
/// contacts, walls); the result becomes current.
pub fn run_tick(world: &mut World, resolver: &mut RegionResolver) -> ResolverStats {
    let stats = resolver.run::<Sand>(world).unwrap();
    world.swap_buffers();
    stats
}
