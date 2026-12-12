//! Spheres of different sizes and masses in the order-free solver.

mod common;

use common::keyed_pile::{jittered_grains, pyramid};
use common::mixed_scene::*;
use common::sand_scene::{params, shuffled, DIAMETER};
use latch_core::collision::{RegionResolver, ResolverConfig, ResolverError, SleepParams, SphereBody, SphereParams};
use latch_core::scheduler::Key;

const PASSES: usize = 10;

/// Two spheres that meet a little off centre, in empty space.
fn hit(masses: (u32, u32), speed: i16, sleep: SleepParams) -> MixedRun {
    let balls = vec![
        Ball::new(1, [-60_000, 0, 0], 2_000, masses.0).moving([speed, 0, 0]),
        Ball::new(2, [0, 500, 0], 3_000, masses.1),
    ];
    MixedRun::new(MixedScene::of(balls), SphereParams { sleep, ..empty_space() }, order_free(PASSES))
}

/// Velocities are stored in whole units per tick, so a body's momentum is
/// known to half its mass. A hit may take a few ticks, each rounding once.
#[test]
fn a_hit_keeps_the_momentum_at_any_mass_ratio() {
    for masses in [(1, 1), (1, 10), (10, 1), (1, 100), (100, 1), (1, 1_000), (1_000, 1)] {
        for speed in [300, 3_000, 20_000] {
            let mut run = hit(masses, speed, SleepParams::OFF);
            let before = run.momentum();
            run.ticks(60_000 / speed as usize + 20);
            let after = run.momentum();
            // A change below half a unit is not seen, so look at both.
            assert_ne!((run.state(1).1.x, run.state(2).1.x), (speed, 0), "{masses:?} at {speed}: no hit");
            let rounding = 2.0 * f64::from(masses.0 + masses.1);
            for a in 0..3 {
                let lost = (after[a] - before[a]).abs();
                assert!(lost <= rounding, "{masses:?} at {speed}, axis {a}: momentum {before:?} became {after:?}");
            }
            let (one, two) = (run.state(1).1, run.state(2).1);
            let energy = |v: common::sand_scene::Vel, m: u32| f64::from(m) * [v.x, v.y, v.z].iter().map(|&c| f64::from(c).powi(2)).sum::<f64>();
            let start = f64::from(masses.0) * f64::from(speed).powi(2);
            assert!(energy(one, masses.0) + energy(two, masses.1) <= start * 1.01, "{masses:?} at {speed}: a hit made energy");
        }
    }
}

/// A sleeping pebble does not stop a truck, and the two keep the momentum.
#[test]
fn a_sleeping_body_is_moved_in_the_tick_it_is_hit() {
    for masses in [(1, 1), (100, 1), (1_000, 1), (1, 10)] {
        let mut asleep = hit(masses, 3_000, SleepParams { ticks: 5, ..SleepParams::for_diameter(DIAMETER) });
        let before = asleep.momentum();
        asleep.ticks(15);
        assert_eq!(asleep.stats.asleep, 1);
        asleep.ticks(10);
        let after = asleep.momentum();
        assert!(asleep.state(2).1.x > 0, "{masses:?}: not moved");
        assert!((after[0] - before[0]).abs() <= 2.0 * f64::from(masses.0 + masses.1), "{masses:?}: {before:?} became {after:?}");
    }
}

/// A light sphere at rest against a heavy one, hit by another heavy one.
#[test]
fn a_light_body_between_heavy_ones_is_not_squeezed_through() {
    for mass in [1, 10, 100, 1_000] {
        for speed in [300, 1_000, 3_000] {
            for aside in [0, 100] {
                let balls = vec![
                    Ball::new(1, [-60_000, 0, 0], 8_000, mass).moving([speed, 0, 0]),
                    Ball::new(2, [0, aside, 0], 2_000, 1),
                    Ball::new(3, [5_000, 0, 0], 8_000, mass),
                ];
                let mut run = MixedRun::new(MixedScene::of(balls), empty_space(), order_free(PASSES));
                let before = run.momentum()[0];
                let name = format!("mass {mass}, speed {speed}, {aside} aside");
                for tick in 0..300 {
                    run.tick();
                    let at = |k| run.state(k).0;
                    let (left, light, right) = (at(1), at(2), at(3));
                    let from_axis = f64::from(light.y).hypot(f64::from(light.z));
                    // Pressed out sideways, like a cherry stone, is right.
                    let between = left.x < light.x && light.x < right.x;
                    assert!(between || from_axis > 3_000.0, "{name}: passed through in tick {tick}");
                    let gap = distance(left, right);
                    assert!(gap > 8_000.0 - 100.0, "{name}: the heavy ones overlap, {gap} apart in tick {tick}");
                }
                let after = run.momentum()[0];
                assert!((after - before).abs() <= 0.02 * before, "{name}: momentum {before} became {after}");
            }
        }
    }
}

/// A big ball set down, and dropped, on a bed of sand.
#[test]
fn a_heavy_ball_rests_on_light_grains() {
    const BALL: u64 = 1 << 20;
    for (diameter, mass) in [(2 * DIAMETER, 10), (3 * DIAMETER, 100), (3 * DIAMETER, 1_000), (DIAMETER, 1_000)] {
        for drop in [0, 10 * DIAMETER] {
            let bed = jittered_grains(12, 12, 8, 300);
            let mut balls: Vec<Ball> = bed.into_iter().map(|(k, p)| Ball::new(k.0, [p.x, p.y, p.z], DIAMETER, 1)).collect();
            balls.push(Ball::new(BALL, [300, 9 * DIAMETER + diameter / 2 + drop, 100], diameter, mass));
            let name = format!("{diameter} wide, mass {mass}, dropped {drop}");
            let mut run = MixedRun::new(MixedScene::of(balls), params(7 * DIAMETER), order_free(PASSES));
            let mut worst = 0.0f64;
            for _ in 0..60 {
                run.ticks(10);
                worst = worst.max(run.overlap().0);
            }
            assert!(worst < 15.0, "{name}: overlap {worst:.1}% of a grain");
            let height = run.state(BALL).0.y - diameter / 2;
            assert!(height > 5 * DIAMETER, "{name}: sank to {height}");
            assert_eq!(run.state(BALL).1.rest, 30, "{name}: the ball does not sleep");
            run.ticks(400);
            let later = run.state(BALL).0.y - diameter / 2;
            assert!((later - height).abs() <= DIAMETER / 20, "{name}: sank on from {height} to {later}");
            assert!(run.stats.asleep * 100 >= run.stats.grains * 99, "{name}: {} asleep", run.stats.asleep);
        }
    }
}

/// Nothing but friction and weight holds a pyramid on an open floor. Grains
/// that stand still must count as support from the first pass on, or it
/// slumps to two thirds of its height.
#[test]
fn a_free_standing_pyramid_does_not_slump() {
    let grains = pyramid(10);
    let top = grains.iter().map(|g| g.1.y).max().unwrap();
    for sleep in [SleepParams::OFF, SleepParams::for_diameter(DIAMETER)] {
        for mass in [1, 100] {
            // `mass`: that of the topmost grain.
            let ball = |&(k, p): &(Key, common::sand_scene::Pos)| Ball::new(k.0, [p.x, p.y, p.z], DIAMETER, if p.y == top { mass } else { 1 });
            let scene = MixedScene::of(grains.iter().map(ball).collect());
            let mut run = MixedRun::new(scene, SphereParams { sleep, ..params(100 * DIAMETER) }, order_free(PASSES));
            run.ticks(2_000);
            let height = run.states().values().map(|s| s.0.y).max().unwrap();
            assert!(height > top - DIAMETER / 5, "top grain {mass}, {sleep:?}: slumped from {top} to {height}");
        }
    }
}

/// Diameters 1,500 to 7,500, masses 1 to 1,280.
#[test]
fn a_mixed_pile_settles_and_sleeps() {
    for seed in [1, 2, 3] {
        let pile = mixed_pile(800, [-14_000, 0, -14_000], [14_000, 14_000], seed);
        let mut run = MixedRun::new(pile, boxed(14_000, 14_000), order_free(PASSES));
        run.ticks(1_000);
        let (worst, mean) = run.overlap();
        println!("seed {seed}: overlap worst {worst:.1}%, mean {mean:.2}% of the smaller, {} of {} asleep", run.stats.asleep, run.stats.grains);
        assert!(worst < 20.0 && mean < 1.0, "seed {seed}: overlap {worst}%, mean {mean}%");
        assert!(run.stats.asleep * 100 >= 98 * run.stats.grains, "seed {seed}: {} asleep", run.stats.asleep);
        for (key, (pos, _)) in run.states() {
            let r = run.scene.diameters()[&key] / 2;
            assert!(pos.y >= r && pos.x.abs() <= 14_000 - r + 1 && pos.z.abs() <= 14_000 - r + 1, "{key:?} is in a wall");
        }
    }
}

#[test]
fn any_storage_order_and_thread_count_gives_the_same_bits() {
    let mut scene = mixed_pile(600, [-14_000, 0, -14_000], [14_000, 14_000], 4);
    // A chain of heavy and light spheres through it.
    let chained: Vec<Key> = shuffled(600, 9).into_iter().take(12).map(|i| Key(i as u64)).collect();
    for pair in chained.windows(2) {
        let at = |k: Key| scene.balls[k.0 as usize];
        let length = distance_of(at(pair[0]), at(pair[1]));
        scene.link(pair[0], pair[1], length);
    }
    let run = |order: u64, threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut run = MixedRun::new(scene.clone(), boxed(14_000, 14_000), order_free(PASSES));
            run.world = scene.world(order);
            let mut seen = Vec::new();
            for _ in 0..15 {
                run.ticks(20);
                seen.push(run.states());
            }
            seen
        })
    };
    let expected = run(1, 1);
    for (order, threads) in [(2, 1), (3, 4), (4, 8)] {
        assert!(run(order, threads) == expected, "order {order}, {threads} threads");
    }
}

fn distance_of(a: Ball, b: Ball) -> i32 {
    (0..3).map(|k| f64::from(a.pos[k] - b.pos[k]).powi(2)).sum::<f64>().sqrt().round() as i32
}

/// An immovable sphere holds what falls on it, and one that moves pushes a
/// heavy body along without slowing down.
#[test]
fn an_immovable_body_gives_way_to_nothing() {
    const FIXED: u32 = SphereBody::IMMOVABLE;
    let rest = MixedScene::of(vec![
        Ball::new(1, [0, 10_000, 0], 4_000, FIXED),
        Ball::new(2, [0, 16_000, 0], 2_000, 1_000),
    ]);
    let mut run = MixedRun::new(rest, params(50_000), order_free(PASSES));
    run.ticks(200);
    assert_eq!(run.state(1).0.y, 10_000);
    assert!((run.state(2).0.y - 13_000).abs() <= 100, "{:?}", run.state(2));

    let push = MixedScene::of(vec![
        Ball::new(1, [0, 0, 0], 4_000, FIXED).moving([500, 0, 0]),
        Ball::new(2, [6_000, 0, 0], 4_000, 1_000),
    ]);
    let mut run = MixedRun::new(push, empty_space(), order_free(PASSES));
    run.ticks(100);
    assert_eq!((run.state(1).0.x, run.state(1).1.x), (50_000, 500));
    assert_eq!(run.state(2).1.x, 500);
    assert!(run.overlap().0 < 1.0);
}

#[test]
fn misuse_is_an_error() {
    let run = |scene: &MixedScene, config: ResolverConfig| {
        RegionResolver::new(empty_space(), config).run::<common::sand_scene::Sand>(&mut scene.world(1)).map(|_| ())
    };
    let good = MixedScene::of(vec![Ball::new(1, [0; 3], 2_000, 5)]);
    assert!(run(&good, order_free(PASSES)).is_ok());
    assert!(matches!(run(&good, ResolverConfig::default()), Err(ResolverError::BodiesNeedOrderFree)));
    for (diameter, mass) in [(0, 1), (-5, 1), (2_000, 0)] {
        let bad = MixedScene::of(vec![Ball::new(1, [0; 3], diameter, mass)]);
        assert!(matches!(run(&bad, order_free(PASSES)), Err(ResolverError::BadBody { key: Key(1), .. })));
    }
    for (other, length) in [(1, 2_000), (2, 0)] {
        let mut bad = MixedScene::of(vec![Ball::new(1, [0; 3], 2_000, 1), Ball::new(2, [9_000, 0, 0], 2_000, 1)]);
        bad.link(Key(1), Key(other), length);
        assert!(matches!(run(&bad, order_free(PASSES)), Err(ResolverError::BadLink { .. })));
    }
}
