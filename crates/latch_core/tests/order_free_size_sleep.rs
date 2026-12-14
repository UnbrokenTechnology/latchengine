//! The issue #53 piles and mixed-mass and equal-sphere controls.

mod common;

use common::mixed_scene::Ball;
use common::pressed_in::Pile;
use latch_core::collision::SphereBody;

#[test]
#[ignore = "measurement"]
fn measure_size_sleep_piles() {
    let kinds: [(&str, fn(&mut Ball), u64); 3] = [
        ("only sizes differ", |b| b.body.mass = 1, 9),
        ("sizes and masses differ", |_| {}, 3),
        ("all alike", |b| b.body = SphereBody { diameter: 1_500, mass: 1 }, 3),
    ];
    for (kind, change, seeds) in kinds {
        for seed in 1..=seeds {
            let watch = Pile::changed(2_880, seed, 10, change).watch(1_500);
            println!("{kind}, {seed}: {watch:?}");
        }
    }
}
