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

/// Continue the same fall past the first checkpoint. A low awake count
/// can be temporary while a disturbance travels through the pile.
#[test]
#[ignore = "long pile measurement"]
fn follow_piles_through_three_thousand_ticks() {
    for seed in (53170..53190).chain([43171]) {
        for equal in [true, false] {
            let mut pile = Pile::changed(2_880, seed, 10, |b| {
                if equal {
                    b.body.mass = 1;
                }
            });
            let first = pile.watch(1_500);
            println!("FALL {seed} {equal} 1500 {first:?}");
            if first.awake_at_end == 0 {
                let settled = pile.run.states();
                pile.run.ticks(1_500);
                assert_eq!(pile.run.stats.asleep, 2_880);
                assert_eq!(pile.run.states(), settled);
                println!("FALL {seed} {equal} 3000 unchanged");
            } else {
                let second = pile.watch(1_500);
                println!("FALL {seed} {equal} 3000 {second:?}");
            }
        }
    }
}
