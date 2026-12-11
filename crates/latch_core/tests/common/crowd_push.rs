//! A crowd pushed sideways: sets every grain's horizontal velocity and
//! moves it by that much, with no wall clamp.

use super::sand_scene::{Pos, Vel};
use latch_core::ecs::{Component, World};

/// Set every grain's horizontal velocity, then move by it (a crowd
/// pushing into a wall harder than gravity pushes into the floor).
pub fn shove_sideways(world: &mut World, vx: i16) {
    let ids = [Pos::id(), Vel::id()];
    world.for_each(&ids, |storage| {
        let pages = storage.column(ids[0]).unwrap().page_count();
        for page in 0..pages {
            let range = storage.column(ids[0]).unwrap().page_range(page);
            let (pos_col, vel_col) = storage.columns_mut_pair(ids[0], ids[1]).unwrap();
            let (pos_r, pos_w) = pos_col.slice_rw_typed::<Pos>(range.clone()).unwrap();
            let (vel_r, vel_w) = vel_col.slice_rw_typed::<Vel>(range).unwrap();
            for i in 0..pos_r.len() {
                pos_w[i] = Pos { x: pos_r[i].x + i32::from(vx), y: pos_r[i].y };
                vel_w[i] = Vel { x: vx, y: vel_r[i].y };
            }
        }
    });
    world.swap_buffers();
}

