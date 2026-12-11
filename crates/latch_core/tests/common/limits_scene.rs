//! Scenes for the resolver's limits: grains of any diameter, a movement
//! step without speed or wall clamps, and piles of a chosen depth.

use super::sand_scene::{box_walls, move_all, states_by_entity, Pos, Vel};
use latch_core::collision::{ResolverConfig, SphereParams};
use latch_core::ecs::World;

/// poc4's contact constants for grains of `diameter` in a box of `±half_width`.
pub fn params_for(diameter: i32, half_width: i32) -> SphereParams {
    SphereParams {
        diameter,
        walls: box_walls(diameter, half_width),
        linear_damping: 0.96,
        tangent_friction: 0.2,
        axis_jitter_epsilon: 0.000_1,
        axis_jitter_push: 1.0,
    }
}

/// Blocks big enough that the whole scene is one region: no seams.
pub fn one_region() -> ResolverConfig {
    ResolverConfig {
        block_shift: 8,
        target_region_grains: usize::MAX,
        max_region_blocks: usize::MAX,
        ..ResolverConfig::default()
    }
}

/// Movement with no speed clamp and no wall clamp: velocity += gravity,
/// position += velocity. Only the resolver keeps grains inside the box.
pub fn free_step(world: &mut World, gravity: i16) {
    move_all(world, |p, v| {
        let vy = v.y.saturating_add(gravity);
        let pos = Pos { x: p.x + i32::from(v.x), y: p.y + i32::from(vy), z: p.z + i32::from(v.z) };
        (pos, Vel { y: vy, ..v })
    });
}

/// A box `cols × cols` diameters wide filled with `layers` layers of
/// touching grains (a silo: grains cannot spread sideways, so the column
/// carries its whole weight). Returns the half width.
pub fn spawn_silo(world: &mut World, diameter: i32, cols: usize, layers: usize) -> i32 {
    let half_width = cols as i32 * diameter / 2;
    for layer in 0..layers as i32 {
        for row in 0..cols as i32 {
            for col in 0..cols as i32 {
                let x = -half_width + diameter / 2 + col * diameter;
                let z = -half_width + diameter / 2 + row * diameter;
                let y = diameter / 2 + layer * diameter;
                latch_core::spawn!(world, Pos { x, y, z }, Vel::ZERO);
            }
        }
    }
    half_width
}

/// True when every grain's centre is inside the box of `params`.
pub fn all_inside(world: &World, params: &SphereParams) -> bool {
    states_by_entity(world).iter().all(|(_, p, _)| params.walls.contains([p.x, p.y, p.z]))
}
