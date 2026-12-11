//! A grain fired at a grain, at a wall of grains and at the box wall.

mod common;

use common::tunnel_scene::{passes_through, speeds, Target, D};

#[test]
fn a_grain_slower_than_one_diameter_per_tick_does_not_pass_through() {
    assert!(!passes_through(Target::Grain, D - 1));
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
