//! One simulation tick as the tests and the benchmark run it.

use super::sand_scene::{gravity_step, Sand};
use latch_core::collision::{RegionResolver, ResolverStats, SphereParams};
use latch_core::ecs::World;

/// poc4's movement step, then the resolver; leaves the result current.
pub fn collision_tick(world: &mut World, resolver: &mut RegionResolver, params: &SphereParams) -> ResolverStats {
    gravity_step(world, params);
    let stats = resolver.run::<Sand>(world).unwrap();
    world.swap_buffers();
    stats
}

/// A tick with free movement (no speed or wall clamp, `gravity` per tick),
/// then the resolver; only the resolver keeps grains apart and inside.
pub fn free_tick(world: &mut World, resolver: &mut RegionResolver, gravity: i16) -> ResolverStats {
    super::limits_scene::free_step(world, gravity);
    let stats = resolver.run::<Sand>(world).unwrap();
    world.swap_buffers();
    stats
}
