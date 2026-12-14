//! A small or light sphere between big or heavy ones: what presses on it has
//! to go through it, and it has to get out of the way.

mod common;

use common::mixed_scene::*;
use common::pressed_in::Pile;
use common::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{RegionResolver, SleepParams, SphereBody, SphereParams};
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::spawn;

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

/// Size alone did it too: big spheres have many neighbours, and the small
/// one's way out was split by that number. (Not checked: that these piles fall
/// asleep. The first does so after 1,800 ticks, the third trembles for good,
/// by up to 40 units (0.4 mm) per tick. See "Not done yet" in the document.)
#[test]
fn nothing_stays_pressed_in_if_only_the_sizes_differ() {
    for seed in [1, 2, 3] {
        let watch = Pile::changed(2_880, seed, PASSES, |b| b.body.mass = 1).watch(1_500);
        println!("seed {seed}: {watch:?}");
        watch.check(&format!("one mass, seed {seed}"));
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

fn light_row(lights: i32, mass: u32, speed: i16) -> MixedScene {
    let mut balls = vec![Ball::new(1, [-60_000, 0, 0], 8_000, mass).moving([speed, 0, 0])];
    balls.extend((0..lights).map(|l| Ball::new(2 + l as u64, [l * 2_000, 0, 0], 2_000, 1)));
    balls.push(Ball::new(99, [3_000 + 2_000 * lights, 0, 0], 8_000, mass));
    MixedScene::of(balls)
}

fn bent_row(speed: i16) -> MixedScene {
    MixedScene::of(vec![
        Ball::new(1, [-60_000, 0, 0], 8_000, 1_000).moving([speed, 0, 0]),
        Ball::new(2, [0, 0, 0], 2_000, 1),
        Ball::new(3, [1_920, 560, 0], 2_000, 1),
        Ball::new(4, [3_840, 0, 0], 2_000, 1),
        Ball::new(99, [8_840, 0, 0], 8_000, 1_000),
    ])
}

fn light_cluster(speed: i16) -> MixedScene {
    MixedScene::of(vec![
        Ball::new(1, [-60_000, 0, 0], 3_200, 1_000).moving([speed, 0, 0]),
        Ball::new(2, [0, -1_000, 0], 2_000, 1),
        Ball::new(3, [0, 1_000, 0], 2_000, 1),
        Ball::new(4, [2_000, -1_000, 0], 2_000, 1),
        Ball::new(5, [2_000, 1_000, 0], 2_000, 1),
        Ball::new(99, [4_400, 0, 0], 3_200, 1_000),
    ])
}

#[test]
fn light_rows_share_the_impulse_on_the_impact_tick() {
    for (lights, passes) in [(2, PASSES), (3, PASSES), (8, PASSES), (16, 20)] {
        for (speed, shift) in [(300, 0), (3_000, 0), (3_000, 999), (3_000, 1_999)] {
            let mut scene = light_row(lights, 1_000, speed);
            scene.balls[0].pos[0] += shift;
            let mut run = MixedRun::new(scene, empty_space(), order_free(passes));
            let expected = (f64::from(speed) * 1_000.0 / f64::from(2_000 + lights)).round() as i16;
            let hit = (55_000 - shift + i32::from(speed) - 1) / i32::from(speed);
            for tick in 1..=hit + 20 {
                run.tick();
                assert!(run.overlap().0 <= 0.05, "{lights} lights, speed {speed}, tick {tick}: {:?}", run.overlap());
                if tick >= hit {
                    for (key, (_, vel)) in run.states() {
                        assert_eq!([vel.x, vel.y, vel.z], [expected, 0, 0], "{lights} lights, speed {speed}, tick {tick}, {key:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_symmetric_cluster_passes_the_impact_under_shuffling_and_border_copies() {
    use common::mixed_pair::{first_mixed_difference, one_mixed_server, MixedPair, Reach};
    use latch_core::scheduler::TickInputs;

    let mut scene = light_cluster(3_000);
    // A late impact leaves room for the light spheres to separate sideways
    // within the search envelope before the tick ends.
    scene.balls[0].pos[0] = -62_300;
    let params = empty_space();
    let config = order_free(PASSES);
    let mut run = MixedRun::new(scene.clone(), params, config);
    let mut reversed = MixedRun::new(scene.clone(), params, config);
    reversed.world = scene.world(23);
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let four = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    for tick in 1..=30 {
        one.install(|| run.tick());
        four.install(|| reversed.tick());
        assert_eq!(run.states(), reversed.states());
        assert!(run.overlap().0 <= 0.1, "tick {tick}: {:?}", run.overlap());
        if tick == 20 {
            assert!(run.state(99).1.x > 10, "{:?}", run.states());
            assert!(run.state(3).1.y > 3_000);
            assert_eq!(run.state(2).1.y, -run.state(3).1.y);
            assert_eq!(run.state(99).1.y, 0);
            assert!((run.momentum()[0] - 3_000_000.0).abs() <= 1_002.0);
        }
    }

    // Each server sees the impact across the border, but leaves a remote
    // sphere on the other side out of its copies.
    scene.balls.push(Ball::new(100, [-1_000_000, 0, 0], 2_000, 1));
    scene.balls.push(Ball::new(101, [1_000_000, 0, 0], 2_000, 1));
    let distance = RegionResolver::new(params, config).copy_distance(3_200, 5_000);
    let mut single = one_mixed_server(&scene, params, config);
    let mut pair = MixedPair::new(&scene, params, config, 1_000, Reach::Groups(distance as f64));
    assert!(!pair.copied[0].contains(&Key(101)) && !pair.copied[1].contains(&Key(100)));
    assert_eq!(first_mixed_difference(&mut pair, &mut single, 30, |_| TickInputs::new(), |_, _| {}), None);
    assert!(pair.handed_over > 0);
}

#[test]
#[ignore = "measurement"]
fn measure_impact_shapes() {
    for speed in [300, 3_000] {
        for (label, scene, passes) in [
            ("8 straight lights", light_row(8, 1_000, speed), PASSES),
            ("9 straight lights", light_row(9, 1_000, speed), PASSES),
            ("16 straight lights", light_row(16, 1_000, speed), 20),
            ("bent row", bent_row(speed), PASSES),
            ("2-by-2 cluster", light_cluster(speed), PASSES),
        ] {
            let mut run = MixedRun::new(scene, empty_space(), order_free(passes));
            let mut worst: f64 = 0.0;
            let mut line = String::new();
            let mut since_hit = None;
            for tick in 1..=1_000 {
                run.tick();
                worst = worst.max(run.overlap().0);
                if run.state(2).1.x != 0 && since_hit.is_none() {
                    since_hit = Some(tick);
                }
                if let Some(hit) = since_hit {
                    let age = tick - hit;
                    if [0, 1, 10, 600].contains(&age) {
                        line += &format!(" | {age}: {} and {}", run.state(1).1.x, run.state(99).1.x);
                    }
                    if age >= 600 {
                        break;
                    }
                }
            }
            println!("{label}, speed {speed}, {passes} passes: {worst:.3}% peak overlap{line}");
        }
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
                let scene = light_row(lights, mass, speed);
                let mut run = MixedRun::new(scene, empty_space(), order_free(PASSES));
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
