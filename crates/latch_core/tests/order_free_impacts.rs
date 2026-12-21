//! Impacts on sleeping rows and on piles under gravity.
mod common;

use common::mixed_scene::*;
use common::pressed_in::Pile;
use common::sand_scene::{Pos, Vel};
use latch_core::collision::SleepParams;
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::spawn;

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

fn impact(kind: &str, n: i32, mass: u32, speed: i16, passes: usize) -> MixedRun {
    let mut params = empty_space();
    let mut scene = match kind {
        "bend" => bent_row(speed),
        "cluster" => light_cluster(speed),
        _ => light_row(n, mass, speed),
    };
    if kind == "free" {
        return MixedRun::new(scene, params, order_free(passes));
    }
    params.gravity = [0, -50, 0];
    params.sleep = SleepParams::for_diameter(2000);
    params.walls.min[1] = 0;
    params.tangent_friction = 0.;
    // Equal radii keep the line of centres horizontal on the floor.
    for b in &mut scene.balls {
        b.pos.swap(1, 2);
        b.body.diameter = 2000;
        if b.key == Key(1) || b.key == Key(99) {
            b.body.mass = mass;
        }
        if b.key == Key(99) {
            b.pos[0] -= if kind == "cluster" { 668 } else { 3000 };
        }
        if b.key == Key(1) {
            b.pos[0] = if kind == "cluster" { -1732 } else { -2000 };
            b.pos[0] -= if speed == 300 { 100 } else { 1000 };
        }
        if kind == "drop" {
            b.pos[1] = 2000 * n - b.pos[0];
            b.pos[0] = 0;
            if b.key == Key(1) {
                b.vel = [0, 50 - speed, 0];
            }
        }
    }
    if kind == "drop" {
        scene.balls.push(Ball::new(100, [0, 2000 * n + 2000, 0], 2000, mass));
        for b in &mut scene.balls {
            if b.key == Key(1) {
                b.pos[1] += 2000;
            }
        }
    }
    start(scene, params, order_free(passes))
}

fn start(scene: MixedScene, params: latch_core::collision::SphereParams, config: latch_core::collision::ResolverConfig) -> MixedRun {
    let mut world = World::new();
    for b in &scene.balls {
        let [x, y, z] = b.vel;
        let rest = if b.key == Key(1) { 0 } else { params.sleep.ticks };
        spawn!(world, b.key, Pos::at(b.pos), Vel { x, y, z, rest, ..Vel::ZERO }, b.body);
    }
    let mut run = MixedRun::new(scene, params, config);
    run.world = world;
    run
}

// Tick 1 includes impact. Zero in the time column means the far end
// never reached 95% of straight-line common speed. A grounded stack
// has no such target. Count a crossing if the relative position turns
// through at least 90 degrees and sweeps inside the larger radius.
fn measure(kind: &str, n: i32, mass: u32, speed: i16, passes: usize) {
    watch(kind, n, mass, speed, impact(kind, n, mass, speed, passes));
}

fn watch(kind: &str, n: i32, mass: u32, speed: i16, mut run: MixedRun) {
    let start = if kind == "free" { 55000 / i32::from(speed) } else { 0 };
    run.ticks(start as usize);
    let axis = if kind == "drop" { 1 } else { 0 };
    let velocity = |v: Vel| if axis == 1 { -v.y } else { v.x };
    let goal = 0.95 * f64::from(speed) * f64::from(mass) / f64::from(2 * mass + n as u32);
    let initial = run.momentum()[axis];
    let energy = |run: &MixedRun| {
        let s = run.states();
        run.scene
            .balls
            .iter()
            .map(|b| {
                let (p, v) = s[&b.key];
                f64::from(b.body.mass)
                    * ([v.x, v.y, v.z].map(|w| f64::from(w).powi(2)).iter().sum::<f64>()
                        + if axis == 1 { 100. * f64::from(p.y) } else { 0. })
            })
            .sum::<f64>()
    };
    let e = energy(&run);
    let (mut peak, mut gain, mut t, mut through) = (0f64, 0f64, 0, 0);
    for tick in 1..=601 {
        let prev = run.states();
        run.tick();
        let s = run.states();
        if t == 0 && f64::from(velocity(s[&Key(99)].1)) >= goal {
            t = tick;
        }
        peak = peak.max(run.overlap().0);
        gain = gain.max(energy(&run) / e - 1.);
        for (i, b) in run.scene.balls.iter().enumerate() {
            for c in &run.scene.balls[..i] {
                let delta = |a: Pos, b: Pos| [a.x - b.x, a.y - b.y, a.z - b.z].map(f64::from);
                let p = delta(prev[&b.key].0, prev[&c.key].0);
                let q = delta(s[&b.key].0, s[&c.key].0);
                let d = [0, 1, 2].map(|k| q[k] - p[k]);
                let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
                let t = (-dot(p, d) / dot(d, d).max(1.)).clamp(0., 1.);
                let closest = [0, 1, 2].map(|k| p[k] + t * d[k]);
                if dot(p, q) <= 0. && dot(closest, closest).sqrt() < 0.5 * f64::from(b.body.diameter.max(c.body.diameter)) {
                    through += 1;
                }
            }
        }
        if kind == "floor" && mass == 1000 && n == 3 && tick <= 3 {
            println!(
                "TRACE {speed} {tick} {:?}",
                s.values().map(|(_, v)| (v.x, v.rest)).collect::<Vec<_>>()
            );
        }
    }
    println!(
        "ROW {kind} {n} {mass} {speed} {} {} {t} {peak:.2} {:.2} {through} {:.0} {:.4} {}",
        velocity(run.state(1).1),
        velocity(run.state(99).1),
        run.overlap().0,
        run.momentum()[axis] - initial,
        gain * 100.,
        run.stats.grains - run.stats.asleep
    );
}

#[test]
#[ignore = "measurement"]
fn impacts() {
    let passes = std::env::var("PASSES").ok().map(|s| s.parse().unwrap()).unwrap_or(10);
    for mass in [10, 100, 1000] {
        for speed in [300, 3000] {
            for n in [1, 2, 3, 4, 5, 6, 12] {
                for kind in ["floor", "drop", "free"] {
                    measure(kind, n, mass, speed, passes);
                }
            }
            measure("bend", 3, mass, speed, passes);
            measure("cluster", 4, mass, speed, passes);
        }
    }
}
#[test]
#[ignore = "measurement"]
fn scattered() {
    for mass in [10, 100, 1000] {
        let mut pile = Pile::changed(800, 3, 10, |b| b.body.mass = if b.key.0 % 4 == 0 { 1 } else { mass });
        let before = pile.run.momentum();
        let watch = pile.watch(1000);
        println!("PILE {mass} {before:?} {:?} {watch:?}", pile.run.momentum());
    }
}

#[test]
fn a_side_hit_moves_the_sleeping_row_together() {
    for mass in [10, 100, 1000] {
        for speed in [300, 3000] {
            for n in [2, 3, 1, 4, 5, 6, 12] {
                let mut run = impact("floor", n, mass, speed, 10);
                let expected = (f64::from(speed) * f64::from(mass) / f64::from(2 * mass + n as u32)).round() as i16;
                for tick in 1..=20 {
                    run.tick();
                    for (key, (_, v)) in run.states() {
                        assert_eq!(
                            [v.x, v.y, v.z],
                            [expected, 0, 0],
                            "{n} lights, {mass}:1 at {speed}, tick {tick}, {key:?}"
                        );
                    }
                    assert!(run.overlap().0 < 1.);
                }
            }
        }
    }
}

#[test]
fn a_drop_on_a_sleeping_stack_reaches_the_floor() {
    for n in [2, 3, 12] {
        let mut run = impact("drop", n, 1000, 3000, 10);
        for _ in 0..60 {
            run.tick();
            assert!(run.overlap().0 < 1.);
            assert!(run.states().values().all(|(_, v)| v.y.abs() <= 1));
        }
        assert_eq!(run.stats.asleep, run.stats.grains);
    }
}

#[test]
fn a_strike_on_the_border_agrees_with_one_server() {
    use common::mixed_pair::{first_mixed_difference, one_mixed_server, MixedPair, Reach};
    use latch_core::scheduler::TickInputs;
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let four = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    for (kind, n) in [("floor", 12), ("bend", 3), ("cluster", 4)] {
        let run = impact(kind, n, 1000, 3000, 10);
        let params = *run.resolver.params();
        let distance = run.resolver.copy_distance(2000, 6000);
        let mut scene = run.scene;
        // Let the targets go to sleep before the hit.
        scene.balls[0].pos[0] -= 120000;
        let config = order_free(10);
        let mut single = one_mixed_server(&scene, params, config);
        let mut pair = MixedPair::new(&scene, params, config, 1000, Reach::Groups(distance as f64));
        assert_eq!(
            first_mixed_difference(&mut pair, &mut single, 80, |_| TickInputs::new(), |_, _| {}),
            None
        );
        let mut a = MixedRun::new(scene.clone(), params, config);
        let mut b = MixedRun::new(scene.clone(), params, config);
        b.world = scene.world(42);
        for _ in 0..80 {
            one.install(|| a.tick());
            four.install(|| b.tick());
            assert_eq!(a.states(), b.states());
        }
    }
}

#[test]
#[ignore = "measurement beyond the default impact radius"]
fn longer_rows() {
    for passes in [10, 20] {
        println!("passes {passes}");
        for speed in [300, 3000] {
            measure("floor", 24, 1000, speed, passes);
        }
    }
}

#[test]
fn a_push_continues_beyond_the_first_search() {
    let mut run = impact("floor", 24, 1000, 3000, 10);
    for tick in 1..=40 {
        run.tick();
        assert!(run.overlap().0 < 10.);
        if tick >= 2 {
            for (_, v) in run.states().values() {
                assert!((v.x - 1482).abs() <= 3);
            }
        }
    }
}

fn spaced(n: i32, speed: i16, gap: i32) -> MixedRun {
    let run = impact("floor", n, 1000, speed, 10);
    let params = *run.resolver.params();
    let mut scene = run.scene;
    for (index, b) in scene.balls.iter_mut().skip(1).enumerate() {
        b.pos[0] += gap * index as i32;
    }
    start(scene, params, order_free(10))
}

fn bent(speed: i16, x: i32, z: i32, friction: f32) -> MixedRun {
    let run = impact("bend", 3, 1000, speed, 10);
    let mut params = *run.resolver.params();
    params.tangent_friction = friction;
    let mut scene = run.scene;
    scene.balls[2].pos = [x, 0, z];
    scene.balls[3].pos[0] = 2 * x;
    scene.balls[4].pos[0] = 2 * x + 2000;
    start(scene, params, order_free(10))
}

#[test]
#[ignore = "measurement"]
fn more_impacts() {
    for speed in [300, 3000] {
        for n in [3, 6, 12] {
            for gap in [1, 10, 50, 100, 400] {
                watch(&format!("gap{gap}"), n, 1000, speed, spaced(n, speed, gap));
            }
        }
        for n in [1, 2, 3, 4, 5, 6, 12] {
            let run = impact("floor", n, 1000, speed, 10);
            let mut params = *run.resolver.params();
            params.tangent_friction = 0.2;
            params.linear_damping = 0.9;
            watch("normal", n, 1000, speed, start(run.scene, params, order_free(10)));
        }
        for (x, z) in [(1920, 560), (1600, 1200), (1200, 1600)] {
            for friction in [0., 0.2] {
                watch(&format!("bend{x}-{friction}"), 3, 1000, speed, bent(speed, x, z, friction));
            }
        }
    }
}

#[test]
fn the_last_copy_can_decide_which_strike_claims_a_contact() {
    use common::mixed_pair::{first_mixed_difference, one_mixed_server, MixedPair, Reach};
    use latch_core::scheduler::TickInputs;
    for reach in [4, 7, 13, 15, 16] {
        let mut config = order_free(10);
        config.impact_reach = reach;
        let params = empty_space();
        let hops = 3 * reach + 1 + config.iterations;
        let resolver = latch_core::collision::RegionResolver::new(params, config);
        assert_eq!(resolver.copy_distance(7500, 1500), hops as u64 * 8000 + 14 * 3000);
        let first = config.iterations + reach;
        let second = first + 2 * reach;
        // The leftmost body alone belongs to server A. Both strikes can
        // reach the middle weight. The right one wins ties by key unless
        // its own neighbour is already pushing it.
        let scene = MixedScene::of(
            (0..=hops)
                .map(|i| {
                    let mass = if [first, first + reach, second].contains(&i) { 1000 } else { 1 };
                    let speed = if i <= first {
                        12000
                    } else if i == second {
                        -12000
                    } else if i > second {
                        -24000
                    } else {
                        0
                    };
                    Ball::new((hops + 1 - i) as u64, [(i as i32) * 100000, 0, 0], 100000, mass).moving([speed, 0, 0])
                })
                .collect(),
        );
        let differs = |copies| {
            let mut single = one_mixed_server(&scene, params, config);
            let mut pair = MixedPair::new(&scene, params, config, 1, Reach::Nearest(copies));
            first_mixed_difference(&mut pair, &mut single, 1, |_| TickInputs::new(), |_, _| {})
        };
        assert_eq!(differs(hops), None);
        assert_eq!(differs(hops - 1), Some(0), "reach {reach}");
    }
}
#[test]
#[ignore = "reach sweep"]
fn measure_reach() {
    for reach in [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 24, 25] {
        for speed in [300, 3000] {
            for n in 1..=26 {
                let setup = impact("floor", n, 1000, speed, 10);
                let mut config = order_free(10);
                config.impact_reach = reach;
                let mut run = start(setup.scene.clone(), *setup.resolver.params(), config);
                let target = f64::from(speed) * 1000. / f64::from(2000 + n);
                let mut peak = 0f64;
                let mut equal = false;
                let mut t = 0;
                for tick in 1..=20 {
                    run.tick();
                    if tick == 1 {
                        equal = run.states().values().all(|(_, v)| v.x == target.round() as i16);
                    }
                    if t == 0 && f64::from(run.state(99).1.x) >= 0.95 * target {
                        t = tick;
                    }
                    peak = peak.max(run.overlap().0);
                }
                println!("REACH {reach} {speed} {n} {equal} {t} {peak:.2}");
            }
        }
    }
}

#[test]
fn a_push_crosses_small_gaps_without_crushing_the_row() {
    for speed in [300, 3000] {
        for n in [3, 6, 12] {
            for gap in [1, 10, 50, 100, 400] {
                let mut run = spaced(n, speed, gap);
                let target = f64::from(speed) * 1000. / f64::from(2000 + n);
                for _ in 0..20 {
                    run.tick();
                    assert!(run.overlap().0 < 10., "{n} lights at {speed}, gap {gap}");
                }
                assert!(f64::from(run.state(99).1.x) >= target * 0.95, "{n} lights at {speed}, gap {gap}");
            }
        }
    }
}

#[test]
fn lights_that_turn_across_each_others_paths_have_room_to_stop() {
    for (x, z) in [(1920, 560), (1600, 1200), (1200, 1600)] {
        for friction in [0., 0.2] {
            let mut run = bent(3000, x, z, friction);
            for _ in 0..40 {
                run.tick();
                assert!(run.overlap().0 < 10., "offset {z}, friction {friction}");
            }
        }
    }
}

#[test]
#[ignore = "additional falling piles"]
fn more_piles() {
    for seed in 10..20 {
        let watch = Pile::mixed(2880, seed, 10).watch(250);
        println!("seed {seed}: {watch:?}");
    }
}

#[test]
#[ignore = "transmission far beyond the default reach"]
fn distant_end() {
    for n in [48, 96] {
        for speed in [300, 3000] {
            measure("floor", n, 1000, speed, 10);
        }
    }
}

#[test]
fn a_wake_climbs_a_support_but_does_not_jump_a_gap() {
    use latch_core::collision::REST_WOKEN;
    let mut params = empty_space();
    params.gravity = [0, -50, 0];
    params.sleep = SleepParams::for_diameter(2000);
    params.walls.min[1] = 0;
    // Both bottom spheres stand on the floor. The larger one is
    // slightly higher but the gap makes it independent of the stack.
    let scene = MixedScene::of(vec![
        Ball::new(1, [0, 0, 0], 2000, 1000),
        Ball::new(2, [0, 2000, 0], 2000, 1),
        Ball::new(3, [2400, 50, 0], 2100, 1),
    ]);
    let mut world = World::new();
    for b in &scene.balls {
        let rest = if b.key == Key(1) { REST_WOKEN } else { params.sleep.ticks };
        spawn!(world, b.key, Pos::at(b.pos), Vel { rest, ..Vel::ZERO }, b.body);
    }
    let mut run = MixedRun::new(scene, params, order_free(10));
    run.world = world;
    run.tick();
    assert_eq!(run.state(2).1.rest, REST_WOKEN);
    assert_eq!(run.state(3).1.rest, params.sleep.ticks);
}

#[test]
fn disabling_impact_estimates_keeps_the_two_hops_needed_to_wake_a_squeezed_pair() {
    for passes in [0, 1, 2, 10] {
        let mut config = order_free(passes);
        config.impact_reach = 0;
        let resolver = latch_core::collision::RegionResolver::new(boxed(60_000, 60_000), config);
        assert_eq!(resolver.copy_distance(7_500, 1_500), passes.max(2) as u64 * 11_000);
    }
}

/// Issue #63. A slow push on 48 lights reaches the far heavy end only as
/// a fraction of a unit of velocity per tick. Rounded to whole units, it
/// is lost every tick, so the far end never takes the momentum. Whole
/// unit drops of the near end lose more. Fails until #63 is fixed.
#[test]
#[ignore = "issue #63: with the velocity remainder 2,220 is still lost, all of it against the bodies still asleep"]
fn a_slow_push_through_a_long_row_keeps_its_momentum() {
    let mut run = impact("floor", 48, 1000, 300, 10);
    let initial = run.momentum()[0];
    for _ in 0..300 {
        run.tick();
    }
    let lost = initial - run.momentum()[0];
    // Half a unit for each heavy end and each light.
    assert!(lost.abs() <= 0.5 * (2. * 1000. + 48.), "lost {lost} of {initial}");
    assert!(run.state(99).1.x > 0, "far end {:?}", run.state(99));
}


/// The same run with nothing asleep at the start.
fn awake(run: MixedRun) -> MixedRun {
    let params = *run.resolver.params();
    let mut world = World::new();
    for b in &run.scene.balls {
        let [x, y, z] = b.vel;
        spawn!(world, b.key, Pos::at(b.pos), Vel { x, y, z, ..Vel::ZERO }, b.body);
    }
    let mut awake = MixedRun::new(run.scene, params, order_free(10));
    awake.world = world;
    awake
}

// Issue #63. Without the velocity remainder this lost 22,545: gains below
// half a unit a tick were rounded away at both heavy ends, and the impact
// estimate dropped what it rounded towards zero.
#[test]
fn a_slow_push_through_a_long_awake_row_keeps_its_momentum() {
    let mut run = awake(impact("floor", 48, 1000, 300, 10));
    let initial = run.momentum()[0];
    for _ in 0..300 {
        run.tick();
    }
    let lost = initial - run.momentum()[0];
    // Half a unit for each heavy end and each light.
    assert!(lost.abs() <= 0.5 * (2. * 1000. + 48.), "lost {lost} of {initial}");
    assert!(run.state(99).1.x > 0, "far end {:?}", run.state(99));
}

/// Mass times squared speed over all bodies: (as stored, with remainders).
fn energies(run: &MixedRun) -> (f64, f64) {
    use latch_core::collision::GrainComponents;
    let states = run.states();
    let (mut stored, mut exact) = (0., 0.);
    for b in &run.scene.balls {
        let (p, v) = states[&b.key];
        let square = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>();
        stored += f64::from(b.body.mass) * square([v.x, v.y, v.z].map(f64::from));
        exact += f64::from(b.body.mass) * square(common::sand_scene::Sand::load(p, v).exact_velocity().map(|c| f64::from(c) / 256.));
    }
    (stored, exact)
}

// The impact estimate rounds a group towards zero when storing it would
// add energy, and the remainder gives back later what that took out.
// Giving it back must not add energy either: over 1,000 ticks the energy
// with remainders never rises (measured: by 0.0013% of the start once, in
// the spaced row), and what is stored never exceeds the start.
#[test]
fn keeping_remainders_adds_no_energy_over_a_long_push() {
    let runs = [
        ("asleep", impact("floor", 48, 1000, 300, 10)),
        ("awake", awake(impact("floor", 48, 1000, 300, 10))),
        ("fast", impact("floor", 48, 1000, 3000, 10)),
        ("spaced", spaced(12, 300, 100)),
        ("free", impact("free", 48, 1000, 300, 10)),
    ];
    for (name, mut run) in runs {
        let (start, _) = energies(&run);
        let mut low = start;
        for tick in 1..=1000 {
            run.tick();
            let (stored, exact) = energies(&run);
            assert!(stored <= start, "{name} tick {tick}: stored {stored} of {start}");
            assert!(exact - low <= 1e-4 * start, "{name} tick {tick}: {exact} after {low}");
            low = low.min(exact);
        }
    }
}

/// Issue #63: the figures of one slow push, for comparing solver variants.
/// `LOST` momentum and `ENDS` (near and far speed) after 300 and 1,000
/// ticks, `T95` the first tick at which the far end has 95% of the common
/// speed (0: not within 3,000), `RISE` the largest rise of the energy with
/// remainders above an earlier low within 1,000 ticks, in percent of the
/// start, `AWAKE` the bodies not asleep at tick 3,000.
#[test]
#[ignore = "measurement"]
fn slow_push_figures() {
    let profile = std::env::var_os("PROFILE").is_some();
    for (name, n, speed, mut run) in [
        ("asleep48", 48, 300, impact("floor", 48, 1000, 300, 10)),
        ("awake48", 48, 300, awake(impact("floor", 48, 1000, 300, 10))),
        ("asleep96", 96, 300, impact("floor", 96, 1000, 300, 10)),
        ("fast48", 48, 3000, impact("floor", 48, 1000, 3000, 10)),
        ("asleep24", 24, 300, impact("floor", 24, 1000, 300, 10)),
        ("fast96", 96, 3000, impact("floor", 96, 1000, 3000, 10)),
        ("awakefast48", 48, 3000, awake(impact("floor", 48, 1000, 3000, 10))),
    ] {
        let common = f64::from(speed) * 1000. / f64::from(2000 + n);
        let initial = run.momentum()[0];
        let (start, _) = energies(&run);
        let (mut low, mut rise, mut t95) = (start, 0f64, 0);
        let mut out = format!("SLOW {name} common {common:.1}");
        let rises = std::env::var("RISES").is_ok_and(|r| r == name);
        for tick in 1..=3000 {
            let before = run.states();
            run.tick();
            if rises && tick <= 1000 && energies(&run).1 - low > 1e-5 * start {
                let after = run.states();
                let changed: Vec<_> = before.iter().enumerate().filter(|(_, (k, (_, v)))| (after[k].1.x - v.x).abs() > 20).map(|(i, (k, (_, v)))| (i, v.x, v.rest, after[k].1.x)).collect();
                println!("RISES {name} {tick} by {:.4}% {changed:?}", 100. * (energies(&run).1 - low) / start);
            }
            let far = f64::from(run.state(99).1.x);
            if t95 == 0 && far >= 0.95 * common {
                t95 = tick;
            }
            if tick <= 1000 {
                let (_, exact) = energies(&run);
                rise = rise.max(exact - low);
                low = low.min(exact);
            }
            if tick == 300 || tick == 1000 || tick == 3000 {
                let (stored, _) = energies(&run);
                out += &format!(
                    " | t{tick} LOST {:.0} ENDS {} {} E {:.4} OVL {:.2}",
                    initial - run.momentum()[0],
                    run.state(1).1.x,
                    run.state(99).1.x,
                    stored / start,
                    run.overlap().0
                );
            }
            if profile && [1, 2, 3, 5, 10, 20, 50, 100, 300].contains(&tick) {
                let s = run.states();
                println!("PROFILE {name} {tick} {:?}", s.values().map(|(_, v)| (v.x, v.rest)).collect::<Vec<_>>());
            }
        }
        println!("{out} | T95 {t95} RISE {:.4}% AWAKE {}", 100. * rise / start, run.stats.grains - run.stats.asleep);
    }
}
