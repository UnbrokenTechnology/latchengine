//! A crowd pushed sideways: sets every grain's x velocity and moves it by
//! that much, with no wall clamp.

use super::sand_scene::{move_all, Pos, Vel};
use latch_core::ecs::World;

/// Set every grain's x velocity, then move by it (a crowd pushing into a
/// wall harder than gravity pushes into the floor).
pub fn shove_sideways(world: &mut World, vx: i16) {
    move_all(world, |p, v| (Pos { x: p.x + i32::from(vx), ..p }, Vel { x: vx, ..v }));
}
