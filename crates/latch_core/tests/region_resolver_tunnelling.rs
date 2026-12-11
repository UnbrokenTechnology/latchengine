//! There is no continuous collision detection: contacts are found at the
//! end of each tick's movement, so a grain moving one diameter or more per
//! tick (relative to another grain) can end on its far side.

mod common;

use common::limits_scene::*;
use common::sand_scene::{states_by_entity, world_with_rows_per_page, Pos, Sand, Vel};
use latch_core::collision::{RegionResolver, ResolverConfig};

const D: i32 = 2_000;

/// Two grains on one line, no gravity: does the fast one end on the far
/// side of the resting one? Tried from 16 start distances so every phase
/// of the step is covered.
fn passes_through(speed: i32) -> bool {
    (0..16).any(|phase| {
        let mut world = world_with_rows_per_page(64);
        let params = params_for(D, 200 * D);
        let start = -D - 1 - phase * speed / 16;
        latch_core::spawn!(world, Pos { x: start, y: 50 * D + 7 }, Vel { x: speed as i16, y: 0 });
        latch_core::spawn!(world, Pos { x: 0, y: 50 * D }, Vel { x: 0, y: 0 });
        let mut resolver = RegionResolver::new(params, ResolverConfig::default());
        for _ in 0..4 {
            free_step(&mut world, 0);
            resolver.run::<Sand>(&mut world).unwrap();
            world.swap_buffers();
        }
        let states = states_by_entity(&world);
        states[0].1.x > states[1].1.x
    })
}

#[test]
fn a_grain_slower_than_one_diameter_per_tick_does_not_pass_through() {
    assert!(!passes_through(D - 1));
}

#[test]
#[ignore = "measurement"]
fn measure_tunnelling_speed() {
    for share in [0.5, 0.9, 0.99, 1.0, 1.01, 1.1, 1.5, 2.0, 3.0, 8.0] {
        let speed = (f64::from(D) * share) as i32;
        println!("speed {speed:6} units/tick ({share:4} diameters): passes through = {}", passes_through(speed));
    }
}

