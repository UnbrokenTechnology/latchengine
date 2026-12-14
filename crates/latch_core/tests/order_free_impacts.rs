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
    let mut world = World::new();
    for b in &scene.balls {
        let [x, y, z] = b.vel;
        let rest = if b.key == Key(1) { 0 } else { params.sleep.ticks };
        spawn!(world, b.key, Pos::at(b.pos), Vel { x, y, z, rest }, b.body);
    }
    let mut run = MixedRun::new(scene, params, order_free(passes));
    run.world = world;
    run
}

// Tick 1 includes impact. Zero in the time column means the far end
// never reached 95% of straight-line common speed. A grounded stack
// has no such target. Count a crossing if the relative position turns
// through at least 90 degrees and sweeps inside the larger radius.
fn measure(kind: &str, n: i32, mass: u32, speed: i16, passes: usize) {
    let mut run = impact(kind, n, mass, speed, passes);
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
