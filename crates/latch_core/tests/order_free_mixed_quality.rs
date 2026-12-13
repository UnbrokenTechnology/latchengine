//! Measurements of the order-free solver with sizes, masses and links, next
//! to the default solver where that can run the scene at all (it knows only
//! equal spheres without links).
//! `cargo test --release --test order_free_mixed_quality -- --ignored --nocapture --test-threads 1`

mod common;

use common::keyed_pile::{jittered_grains, keyed_world};
use common::mixed_scene::*;
use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{measure_penetration, RegionResolver, ResolverConfig, SphereParams};
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::spawn;
use std::time::Instant;

const PASSES: usize = 10;

fn air() -> SphereParams {
    SphereParams { gravity: [0, GRAVITY, 0], ..empty_space() }
}

/// Equal spheres without components, in either solver.
struct Equal {
    world: World,
    resolver: RegionResolver,
}

impl Equal {
    fn new(world: World, params: SphereParams, order_free: bool) -> Self {
        let config = ResolverConfig { order_free, iterations: PASSES, ..ResolverConfig::default() };
        Self { world, resolver: RegionResolver::new(params, config) }
    }
}

fn solver_name(order_free: bool) -> &'static str {
    if order_free { "order-free" } else { "today" }
}

/// Runs a scene and prints overlap while it moves and at the end, sleepers
/// and time. Overlap in percent of the smaller sphere.
fn report(name: &str, ticks: usize, mut step: impl FnMut() -> (usize, usize), overlap: impl Fn() -> (f64, f64)) {
    let (mut worst, mut time, mut last) = (0.0f64, 0.0, (0, 0));
    for t in 1..=ticks {
        let started = Instant::now();
        last = step();
        if t <= 200 {
            time += started.elapsed().as_secs_f64() * 5.0;
        }
        if t % 5 == 0 {
            worst = worst.max(overlap().0);
        }
    }
    let (end, mean) = overlap();
    println!("| {name} | {worst:.1}% | {end:.1}% | {mean:.2}% | {} of {} | {time:.2} |", last.0, last.1);
}

fn mixed(name: &str, scene: MixedScene, params: SphereParams, ticks: usize) {
    let run = std::cell::RefCell::new(MixedRun::new(scene, params, order_free(PASSES)));
    report(
        name,
        ticks,
        || {
            let mut run = run.borrow_mut();
            run.tick();
            (run.stats.asleep, run.stats.grains)
        },
        || run.borrow().overlap(),
    );
}

fn equal(name: &str, world: impl Fn() -> World, params: SphereParams, ticks: usize) {
    for order_free in [false, true] {
        let run = std::cell::RefCell::new(Equal::new(world(), params, order_free));
        report(
            &format!("{name}, {}", solver_name(order_free)),
            ticks,
            || {
                let run = &mut *run.borrow_mut();
                let stats = run_tick(&mut run.world, &mut run.resolver);
                (stats.asleep, stats.grains)
            },
            || {
                let report = measure_penetration::<Sand>(&run.borrow().world, DIAMETER).unwrap();
                let percent = 100.0 / f64::from(DIAMETER);
                (report.max * percent, report.total / report.overlapping_pairs.max(1) as f64 * percent)
            },
        );
    }
}

/// Grains with one extra in the middle, `drop` above them.
fn ball_on_grains(diameter: i32, mass: u32, drop: i32) -> MixedScene {
    let bed = jittered_grains(12, 12, 8, 300);
    let mut balls: Vec<Ball> = bed.into_iter().map(|(k, p)| Ball::new(k.0, [p.x, p.y, p.z], DIAMETER, 1)).collect();
    balls.push(Ball::new(1 << 20, [300, 9 * DIAMETER + diameter / 2 + drop, 100], diameter, mass));
    MixedScene::of(balls)
}

#[test]
#[ignore = "measurement"]
fn measure_piles() {
    println!("| scene, solver | worst overlap | at the end | mean at the end | asleep | ms/tick |\n|---|---|---|---|---|---|");
    let equal_pile = |count: usize| {
        move || {
            let layers = count / 144;
            keyed_world(&jittered_grains(12, 12, layers, 300), 1)
        }
    };
    for count in [720, 2_880] {
        equal(&format!("{count} equal grains"), equal_pile(count), params(7 * DIAMETER), 1_500);
        for seed in [1, 2, 3] {
            let pile = mixed_pile(count, [-14_000, 0, -14_000], [14_000, 14_000], seed);
            mixed(&format!("{count} mixed, pile {seed}, order-free"), pile, boxed(14_000, 14_000), 1_500);
        }
    }
    for drop in [0, 10 * DIAMETER] {
        let one_more = move || {
            let mut grains = jittered_grains(12, 12, 8, 300);
            grains.push((Key(1 << 20), Pos { x: 300, y: 9 * DIAMETER + DIAMETER / 2 + drop, z: 100 }));
            keyed_world(&grains, 1)
        };
        equal(&format!("equal ball on grains, dropped {drop}"), one_more, params(7 * DIAMETER), 1_500);
        for (diameter, mass) in [(3 * DIAMETER, 100), (3 * DIAMETER, 1_000), (DIAMETER, 1_000)] {
            let name = format!("ball {diameter} wide, mass {mass} on grains, dropped {drop}, order-free");
            mixed(&name, ball_on_grains(diameter, mass, drop), params(7 * DIAMETER), 1_500);
        }
    }
}

/// Total momentum before and after a hit, both spheres free.
#[test]
#[ignore = "measurement"]
fn measure_hits() {
    println!("| masses | speed | solver | momentum after / before |\n|---|---|---|---|");
    for speed in [300i16, 3_000, 20_000] {
        for order_free in [false, true] {
            let mut world = World::new();
            for (key, x, y, v) in [(1, -60_000, 0, speed), (2, 0, 500, 0)] {
                spawn!(world, Key(key), Pos { x, y, z: 0 }, Vel { x: v, ..Vel::ZERO });
            }
            let mut run = Equal::new(world, empty_space(), order_free);
            for _ in 0..60_000 / i32::from(speed) + 50 {
                run_tick(&mut run.world, &mut run.resolver);
            }
            let sum: i32 = states_by_key(&run.world).values().map(|s| i32::from(s.1.x)).sum();
            println!("| 1:1 | {speed} | {} | {:.1}% |", solver_name(order_free), 100.0 * f64::from(sum) / f64::from(speed));
        }
        for masses in [(1, 10), (10, 1), (1, 100), (100, 1), (1, 1_000), (1_000, 1)] {
            let balls = vec![
                Ball::new(1, [-60_000, 0, 0], DIAMETER, masses.0).moving([speed, 0, 0]),
                Ball::new(2, [0, 500, 0], DIAMETER, masses.1),
            ];
            let mut run = MixedRun::new(MixedScene::of(balls), empty_space(), order_free(PASSES));
            let before = run.momentum()[0];
            run.ticks(60_000 / speed as usize + 50);
            println!("| {}:{} | {speed} | order-free | {:.1}% |", masses.0, masses.1, 100.0 * run.momentum()[0] / before);
        }
    }
}

/// Chains, which the default solver cannot run.
#[test]
#[ignore = "measurement"]
fn measure_chains() {
    println!("| chain | worst stretch | stretch at the end | ticks over 1% | energy after 1,000 / 5,000 ticks | ms/tick |\n|---|---|---|---|---|---|");
    let low = 0.75f64.sqrt();
    for (what, direction) in [("hanging", [0.0, -1.0, 0.0]), ("from 30°", [0.5, -low, 0.0]), ("from horizontal", [1.0, 0.0, 0.0])] {
        for links in [10, 50, 200] {
            for ball in [1, 100] {
                let mut run = MixedRun::new(chain(links, 2_000, ball, direction), air(), order_free(PASSES));
                let before = chain_energy(&run, GRAVITY);
                let stretch = |run: &MixedRun| run.link_lengths().iter().map(|l| 100.0 * (l - 1.0).abs()).fold(0.0, f64::max);
                let (mut worst, mut over, mut time, mut early) = (0.0f64, 0, 0.0, 0.0);
                for t in 1..=5_000 {
                    let started = Instant::now();
                    run.tick();
                    time += started.elapsed().as_secs_f64() / 5.0;
                    let now = stretch(&run);
                    worst = worst.max(now);
                    over += usize::from(now > 1.0);
                    if t == 1_000 {
                        early = chain_energy(&run, GRAVITY);
                    }
                }
                let energy = if what == "hanging" { "-".into() } else { format!("{:.1}% / {:.1}%", 100.0 * early / before, 100.0 * chain_energy(&run, GRAVITY) / before) };
                println!("| {links} links, ball {ball}, {what} | {worst:.3}% | {:.3}% | {over} | {energy} | {time:.3} |", stretch(&run));
            }
        }
    }
}
