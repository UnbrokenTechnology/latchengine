//! Scenes for the resolver's limits: grains of any diameter, a movement
//! step without speed or wall clamps, and piles of a chosen depth.

use super::sand_scene::{Pos, Vel};
use latch_core::collision::{DiscParams, ResolverConfig};
use latch_core::ecs::{Component, World};

/// poc4's contact constants for grains of `diameter`, centres kept inside
/// `[-half_width, half_width]` (minus one radius) and above y = 0.
pub fn params_for(diameter: i32, half_width: i32) -> DiscParams {
    DiscParams {
        diameter,
        min_x: -half_width + diameter / 2,
        max_x: half_width - diameter / 2,
        floor_y: diameter / 2,
        linear_damping: 0.96,
        tangent_friction: 0.2,
        axis_jitter_epsilon: 0.000_1,
        axis_jitter_push: 1.0,
    }
}

/// Blocks big enough that the whole scene is one region: no seams.
pub fn one_region() -> ResolverConfig {
    ResolverConfig {
        block_shift: 10,
        target_region_grains: usize::MAX,
        max_region_blocks: usize::MAX,
        ..ResolverConfig::default()
    }
}

/// Movement with no speed clamp and no wall clamp: velocity += gravity,
/// position += velocity. Only the resolver keeps grains inside the box.
pub fn free_step(world: &mut World, gravity: i16) {
    let ids = [Pos::id(), Vel::id()];
    world.for_each(&ids, |storage| {
        let pages = storage.column(Pos::id()).unwrap().page_count();
        for page in 0..pages {
            let range = storage.column(Pos::id()).unwrap().page_range(page);
            let (pos_col, vel_col) = storage.columns_mut_pair(Pos::id(), Vel::id()).unwrap();
            let (pos_r, pos_w) = pos_col.slice_rw_typed::<Pos>(range.clone()).unwrap();
            let (vel_r, vel_w) = vel_col.slice_rw_typed::<Vel>(range).unwrap();
            for i in 0..pos_r.len() {
                let vy = vel_r[i].y.saturating_add(gravity);
                let vx = vel_r[i].x;
                pos_w[i] = Pos { x: pos_r[i].x + i32::from(vx), y: pos_r[i].y + i32::from(vy) };
                vel_w[i] = Vel { x: vx, y: vy };
            }
        }
    });
    world.swap_buffers();
}

/// A box `cols` diameters wide filled with `layers` rows of touching grains
/// (a silo: grains cannot spread sideways, so the column carries its
/// whole weight). Returns the half width.
pub fn spawn_silo(world: &mut World, diameter: i32, cols: usize, layers: usize) -> i32 {
    let half_width = cols as i32 * diameter / 2;
    for row in 0..layers as i32 {
        for col in 0..cols as i32 {
            let x = -half_width + diameter / 2 + col * diameter;
            let y = diameter / 2 + row * diameter;
            latch_core::spawn!(world, Pos { x, y }, Vel { x: 0, y: 0 });
        }
    }
    half_width
}

/// True when every grain's centre is inside the box of `params`.
pub fn all_inside(world: &World, params: &DiscParams) -> bool {
    super::sand_scene::states_by_entity(world)
        .iter()
        .all(|(_, p, _)| p.x >= params.min_x && p.x <= params.max_x && p.y >= params.floor_y)
}
