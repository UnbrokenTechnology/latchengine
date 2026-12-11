//! A crowd pushed sideways: sets every grain's x velocity.

use super::sand_scene::{move_all, Vel};
use latch_core::ecs::World;

/// Set every grain's x velocity (a crowd pushing into a wall harder than
/// gravity pushes into the floor); the resolver moves them.
pub fn shove_sideways(world: &mut World, vx: i16) {
    move_all(world, |p, v| (p, Vel { x: vx, ..v }));
}
