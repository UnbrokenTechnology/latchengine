//! A grain fired at a grain, at a wall of grains and at the box wall, at
//! speeds up to the i16 velocity limit (16 diameters per tick): swept
//! contacts must stop it every time.

mod common;

use common::tunnel_scene::{passes_through, speeds, Target, D};

#[test]
fn nothing_tunnels_at_any_speed_the_velocity_type_allows() {
    for target in [Target::Grain, Target::GrainWall, Target::BoxWall] {
        for (share, speed) in speeds() {
            assert!(!passes_through(target, speed), "{target:?}: passed through at {speed} units/tick ({share} D)");
        }
    }
}

#[test]
#[ignore = "measurement"]
fn measure_tunnelling_speed() {
    for target in [Target::Grain, Target::GrainWall, Target::BoxWall] {
        let line: Vec<String> = speeds()
            .into_iter()
            .map(|(share, speed)| format!("{share}D:{}", if passes_through(target, speed) { "THROUGH" } else { "held" }))
            .collect();
        println!("{target:?}: {}", line.join(" "));
    }
}
