//! The box walls and floor are hard limits on every grain's end point, so
//! no grain may end a tick outside the box: not at any speed, and not under
//! a deep pile pushed into a wall. Grains clamped onto one point separate.

mod common;

use common::crowd_push::shove_sideways;
use common::limits_scene::*;
use common::sand_scene::{states_by_entity, world_with_rows_per_page, Pos, Vel};
use common::sim_tick::run_tick;
use latch_core::collision::{RegionResolver, ResolverConfig};

const D: i32 = 2_000;

/// Fire one grain at the right wall at `speed` units per tick, no gravity.
fn fire_at_wall(speed: i16) -> bool {
    let mut world = world_with_rows_per_page(64);
    let params = params_with_gravity(D, 20 * D, 0);
    latch_core::spawn!(world, Pos { x: 0, y: 5 * D, z: 0 }, Vel { x: speed, ..Vel::ZERO });
    let mut resolver = RegionResolver::new(params, ResolverConfig::default());
    (0..10).all(|_| {
        run_tick(&mut world, &mut resolver);
        all_inside(&world, &params)
    })
}

#[test]
fn walls_hold_at_any_speed() {
    for speed in [100, D / 2, D, 2 * D, 8 * D, i32::from(i16::MAX)] {
        assert!(fire_at_wall(speed as i16), "grain left the box at {speed} units/tick");
    }
}

#[test]
fn walls_and_floor_hold_under_a_deep_pile() {
    // 8 x 8 x 50 silo, every grain shoved toward a wall each tick, and one
    // grain fired into the pile at full i16 speed toward the left wall.
    let mut world = world_with_rows_per_page(256);
    let half_width = spawn_silo(&mut world, D, 8, 50);
    latch_core::spawn!(world, Pos { x: half_width - D, y: 25 * D, z: 0 }, Vel { x: i16::MIN, y: -D as i16, ..Vel::ZERO });
    let params = params_for(D, half_width);
    let mut resolver = RegionResolver::new(params, ResolverConfig::default());
    for t in 0..120 {
        shove_sideways(&mut world, if t % 40 < 20 { 3 * D as i16 } else { -3 * D as i16 });
        run_tick(&mut world, &mut resolver);
        assert!(all_inside(&world, &params), "a grain left the box at tick {t}");
    }
}

/// Two grains clamped into the same corner start at the same point; a
/// fixed normal chosen from the pair parts them.
#[test]
fn coincident_grains_separate() {
    let mut world = world_with_rows_per_page(64);
    let params = params_for(D, 10 * D);
    for _ in 0..2 {
        latch_core::spawn!(world, Pos::at([params.walls.max[0], params.walls.min[1], params.walls.max[2]]), Vel::ZERO);
    }
    let mut resolver = RegionResolver::new(params, ResolverConfig::default());
    for _ in 0..10 {
        run_tick(&mut world, &mut resolver);
    }
    let states = states_by_entity(&world);
    assert_ne!(states[0].1, states[1].1, "two grains still share one point");
}
