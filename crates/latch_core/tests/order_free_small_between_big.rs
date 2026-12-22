//! A small or light sphere between big or heavy ones: what presses on it has
//! to go through it, and it has to get out of the way.

mod common;

use common::mixed_scene::*;
use common::pressed_in::{Pile, Watch};
use common::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{RegionResolver, SleepParams, SphereBody, SphereParams};
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::spawn;
use rayon::prelude::*;

const PASSES: usize = 10;

/// A heavy sphere at rest with a light one touching it, and another heavy
/// one that arrives on the light one's side with `speed`.
fn heavy_light_heavy(mass: u32, speed: i16) -> MixedRun {
    let balls = vec![
        Ball::new(1, [-30_000, 0, 0], 8_000, mass).moving([speed, 0, 0]),
        Ball::new(2, [0, 0, 0], 2_000, 1),
        Ball::new(3, [5_000, 0, 0], 8_000, mass),
    ];
    MixedRun::new(MixedScene::of(balls), empty_space(), order_free(PASSES))
}

/// Hits in this engine have no bounce: what meets goes on together. So the
/// three must end with one common speed, `M·v / (2M + m)`, and they must do
/// so at once, as two heavy spheres without anything between them do.
#[test]
fn the_second_heavy_body_gets_its_half_at_once() {
    for mass in [10, 100, 1_000] {
        for speed in [300, 3_000] {
            let mut run = heavy_light_heavy(mass, speed);
            let name = format!("{mass} : 1 : {mass} at {speed}");
            let before = run.momentum()[0];
            while run.state(1).1.x == speed {
                run.tick();
            }
            run.tick();
            let common = before / f64::from(2 * mass + 1);
            for tick in 1..300 {
                let speeds = [1, 2, 3].map(|k| f64::from(run.state(k).1.x));
                assert!(speeds.iter().all(|v| (v - common).abs() <= 1.0), "{name}: {speeds:?} in tick {tick} after the hit, not {common:.1}");
                run.tick();
            }
            // Speeds are stored in whole units, rounded in two ticks here.
            let rounding = f64::from(2 * mass + 1);
            assert!((run.momentum()[0] - before).abs() <= rounding, "{name}: momentum {before} became {}", run.momentum()[0]);
            assert!(run.overlap().0 < 1.0, "{name}: overlap {:.1}%", run.overlap().0);
        }
    }
}

/// The scene this solver was worst at: 2,880 spheres 1.5 to 7.5 cm wide,
/// masses 1 to 1,280, falling into a box. Small ones were pressed in by up
/// to 80%, and some pair stayed 4 to 19% pressed in.
#[test]
fn nothing_stays_pressed_in_in_a_mixed_pile() {
    for seed in [1, 2, 3] {
        let watch = Pile::mixed(2_880, seed, PASSES).watch(1_500);
        println!("seed {seed}: {watch:?}");
        watch.check(&format!("seed {seed}"));
        assert!(watch.awake_at_end <= 10, "seed {seed}: {} still awake", watch.awake_at_end);
    }
}

/// The deep presses come while a pile falls, and which spheres are caught is
/// chance: more piles, only until they have fallen.
#[test]
fn nothing_goes_through_in_other_piles() {
    for seed in 4..10 {
        let watch = Pile::mixed(2_880, seed, PASSES).watch(250);
        println!("seed {seed}: {watch:?}");
        assert!(watch.passed_through == 0 && watch.worst < 40.0, "seed {seed}: {watch:?}");
    }
}

/// Fast tangential motion used to strike sleepers and keep these piles
/// moving after they had settled.
#[test]
fn same_mass_piles_sleep_without_deep_overlap_or_pass_through() {
    // How deep the worst press of a fall goes is chance: 24% on average, 4%
    // either way (`measure_many_piles`).
    let peak_limit = 35.0;
    for seed in [1, 2, 3, 5] {
        let mut pile = Pile::changed(2_880, seed, PASSES, |b| b.body.mass = 1);
        let watch = pile.watch(1_500);
        let name = format!("one mass, seed {seed}");
        println!("{name}: {watch:?}");
        watch.check(&name);
        assert!(watch.worst < peak_limit, "{name}: {:.1}% peak overlap", watch.worst);
        assert_eq!(watch.awake_at_end, 0, "{name}: spheres still awake");
    }
}

/// Light spheres that move up must not count as ground and lift any weight.
/// While they did, a pile boiled with more passes: ten times its energy.
#[test]
fn more_passes_make_no_energy() {
    for passes in [10, 20, 40] {
        let watch = Pile::mixed(800, 3, passes).watch(400);
        println!("{passes} passes: {watch:?}");
        assert!(watch.energy_made < 0.15, "{passes} passes: made {:.0}% of the energy it began with", 100.0 * watch.energy_made);
        assert!(watch.passed_through == 0 && watch.worst < 40.0, "{passes} passes: {:.1}% pressed in", watch.worst);
    }
}

/// A small sphere stuck between one that does not give way and a sleeper,
/// pressed into both alike, so that it does not move: the sleeper has to
/// wake, or it stays that way for good.
#[test]
fn a_squeezed_body_wakes_the_sleeper_it_is_pressed_against() {
    let params = SphereParams { sleep: SleepParams::for_diameter(2_000), ..empty_space() };
    let mut world = World::new();
    let balls = [(1, 0, 8_000, SphereBody::IMMOVABLE, 0), (2, 4_650, 1_500, 1, 0), (3, 6_300, 2_000, 5, params.sleep.ticks)];
    for (key, x, diameter, mass, rest) in balls {
        spawn!(world, Key(key), Pos { x, y: 0, z: 0 }, Vel { rest, ..Vel::ZERO }, SphereBody { diameter, mass });
    }
    let mut resolver = RegionResolver::new(params, order_free(PASSES));
    for _ in 0..100 {
        resolver.run::<Sand>(&mut world).unwrap();
        world.swap_buffers();
    }
    let x = |k: u64| states_by_key(&world)[&Key(k)].0.x;
    assert!(x(2) - x(1) >= 4_750 - 20, "still pressed in: {} of 4,750", x(2) - x(1));
    assert!(x(3) - x(2) >= 1_750 - 20, "pressed into the sleeper: {} of 1,750", x(3) - x(2));
}

#[test]
fn a_body_squeezed_between_sleepers_can_settle() {
    let params = SphereParams { sleep: SleepParams::for_diameter(2_000), ..empty_space() };
    let mut world = World::new();
    for (key, x, rest) in [(1, 0, params.sleep.ticks), (2, 1_500, 0), (3, 3_000, params.sleep.ticks)] {
        spawn!(world, Key(key), Pos { x, y: 0, z: 0 }, Vel { rest, ..Vel::ZERO });
    }
    let mut resolver = RegionResolver::new(params, order_free(PASSES));
    for _ in 0..100 {
        resolver.run::<Sand>(&mut world).unwrap();
        world.swap_buffers();
    }
    let states = states_by_key(&world);
    assert!(states.values().all(|(_, v)| v.rest == params.sleep.ticks));
    let x = |key| states[&Key(key)].0.x;
    assert!(x(2) - x(1) >= 1_980);
    assert!(x(3) - x(2) >= 1_980);
}

/// `cargo test --release --test order_free_small_between_big -- --ignored --nocapture --test-threads 1`
#[test]
#[ignore = "measurement"]
fn measure_mixed_piles() {
    let kinds: [(&str, fn(&mut Ball)); 4] = [
        ("sizes and masses differ", |_| {}),
        ("only sizes differ", |b| b.body.mass = 1),
        ("only masses differ", |b| b.body.diameter = 1_500),
        ("all alike", |b| b.body = SphereBody { diameter: 1_500, mass: 1 }),
    ];
    for passes in [PASSES, 20] {
        // With more passes only the scene itself.
        for (what, change) in kinds.into_iter().take(if passes == PASSES { 4 } else { 1 }) {
            for seed in [1, 2, 3] {
                println!("{passes} passes, {what}, pile {seed}: {:?}", Pile::changed(2_880, seed, passes, change).watch(1_500));
            }
        }
    }
}

/// One pile says little, as chance decides its worst press: averages over 32.
#[test]
#[ignore = "measurement"]
fn measure_many_piles() {
    let kinds: [(&str, fn(&mut Ball)); 3] = [
        ("sizes and masses differ", |_| {}),
        ("only sizes differ", |b| b.body.mass = 1),
        ("all alike", |b| b.body = SphereBody { diameter: 1_500, mass: 1 }),
    ];
    for (what, change) in kinds {
        let watch = |seed| {
            let mut pile = Pile::changed(2_880, seed, PASSES, change);
            (pile.watch(250), pile.watch(150))
        };
        let seen: Vec<_> = (100..132u64).into_par_iter().map(watch).collect();
        let column = |name: &str, of: &dyn Fn(&(Watch, Watch)) -> f64| {
            let values: Vec<f64> = seen.iter().map(of).collect();
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let spread = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (values.len() - 1) as f64).sqrt();
            println!("{what}, {name}: {mean:.3}, spread {spread:.3}, most {:.1}", values.iter().copied().fold(0.0, f64::max));
        };
        column("worst overlap", &|w| w.0.worst);
        column("ticks over 25%", &|w| w.0.ticks_over_25 as f64);
        column("awake after 250 ticks", &|w| w.0.awake_at_end as f64);
        column("awake after 400 ticks", &|w| w.1.awake_at_end as f64);
        column("worst overlap after 400 ticks", &|w| w.1.worst_at_end);
        column("mean overlap after 400 ticks", &|w| w.1.mean_at_end);
    }
}

/// How long the second heavy body takes to catch up, with 1 to 3 light ones
/// in the row.
#[test]
#[ignore = "measurement"]
fn measure_rows() {
    for lights in [1, 2, 3] {
        for mass in [10, 100, 1_000] {
            for speed in [300i16, 3_000] {
                let mut balls = vec![Ball::new(1, [-60_000, 0, 0], 8_000, mass).moving([speed, 0, 0])];
                balls.extend((0..lights).map(|l| Ball::new(2 + l as u64, [l * 2_000, 0, 0], 2_000, 1)));
                balls.push(Ball::new(99, [3_000 + 2_000 * lights, 0, 0], 8_000, mass));
                let mut run = MixedRun::new(MixedScene::of(balls), empty_space(), order_free(PASSES));
                // The first light one moves as soon as it is hit; the heavy
                // one's loss may be rounded away.
                while run.state(2).1.x == 0 {
                    run.tick();
                }
                let (mut worst, mut line) = (run.overlap().0, String::new());
                for tick in 1..=600 {
                    run.tick();
                    worst = worst.max(run.overlap().0);
                    if [1, 10, 100, 600].contains(&tick) {
                        line += &format!(" | {tick}: {} and {}", run.state(1).1.x, run.state(99).1.x);
                    }
                }
                println!("{lights} light, 1:{mass}, {speed} units/tick: worst overlap {worst:.1}%{line}");
            }
        }
    }
}

/// Milliseconds per tick, nothing asleep.
#[test]
#[ignore = "measurement"]
fn measure_time() {
    let grains = common::keyed_pile::jittered_grains(50, 50, 40, 300);
    let equal = grains.into_iter().map(|(k, p)| Ball::new(k.0, [p.x, p.y, p.z], 2_000, 1)).collect();
    let mixed = mixed_pile(20_000, [-60_000, 0, -60_000], [60_000, 60_000], 1);
    for (what, scene, params) in [
        ("100,000 equal grains", MixedScene::of(equal), common::sand_scene::params(52_000)),
        ("20,000 mixed spheres", mixed, boxed(60_000, 60_000)),
    ] {
        let mut run = MixedRun::new(scene, SphereParams { sleep: SleepParams::OFF, ..params }, order_free(PASSES));
        run.ticks(150);
        let mut times: Vec<f64> = (0..50)
            .map(|_| {
                let started = std::time::Instant::now();
                run.tick();
                started.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{what}: {:.1} ms/tick (median of 50; fastest {:.1})", times[25], times[0]);
    }
}

/// A side hit moves the support but the load still has somewhere to
/// land. Only the support should wake, until it rolls out from under it.
#[test]
fn a_struck_support_can_still_hold_a_sleeping_load() {
    let mut params = empty_space();
    params.gravity = [0, -50, 0];
    params.sleep = SleepParams::for_diameter(2_000);
    params.walls.min[1] = 0;
    let asleep = params.sleep.ticks;
    let mut world = World::new();
    for (key, x, y, speed, rest) in [(1, -2_000, 0, 300, 0), (2, 0, 0, 0, asleep), (3, 0, 2_000, 0, asleep)] {
        let vel = Vel { x: speed, rest, ..Vel::ZERO };
        spawn!(world, Key(key), Pos { x, y, z: 0 }, vel, SphereBody { diameter: 2_000, mass: 1 });
    }
    let mut resolver = RegionResolver::new(params, order_free(PASSES));
    for tick in 1..=6 {
        resolver.run::<Sand>(&mut world).unwrap();
        world.swap_buffers();
        let state = states_by_key(&world);
        let (base, motion) = state[&Key(2)];
        let (load, above) = state[&Key(3)];
        if tick <= 2 {
            assert!(base.x > 0 && motion.rest == 0);
            assert_eq!(above.rest, asleep);
        }
        if tick == 6 {
            assert!(above.rest < asleep && load.y < 2_000);
        }
    }
}

/// The support is rolling more slowly than wake speed. Another 40
/// units will take it out of reach of the first step under gravity.
#[test]
fn a_slowly_withdrawn_support_wakes_its_load() {
    let mut params = empty_space();
    params.gravity = [0, -50, 0];
    params.sleep = SleepParams::for_diameter(2_000);
    params.walls.min[1] = 0;
    let mut world = World::new();
    for (key, x, y, speed, rest) in [(1, 430, 0, 40, 0), (2, 0, 2_000, 0, params.sleep.ticks)] {
        let vel = Vel { x: speed, rest, ..Vel::ZERO };
        spawn!(world, Key(key), Pos { x, y, z: 0 }, vel, SphereBody { diameter: 2_000, mass: 1 });
    }
    let mut resolver = RegionResolver::new(params, order_free(PASSES));
    resolver.run::<Sand>(&mut world).unwrap();
    world.swap_buffers();
    assert_eq!(states_by_key(&world)[&Key(2)].1.rest, 0);
}
