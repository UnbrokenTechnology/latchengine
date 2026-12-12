//! Measurements: what the order-free solver costs in quality and time
//! against the default one, at equal and at higher pass counts.
//! `cargo test --release --test order_free_quality -- --ignored --nocapture --test-threads 1`

mod common;

use common::car_queue::{car_params, cars, CAR, PUSH_TICKS, RAM_SPEED};
use common::keyed_pile::{jittered_grains, keyed_world};
use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{measure_penetration, RegionResolver, ResolverConfig, SleepParams, SphereParams};
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::spawn;
use std::time::Instant;

/// (order-free?, passes), today's setting first.
const SOLVERS: [(bool, usize); 4] = [(false, 10), (true, 10), (true, 20), (true, 40)];

fn resolver(params: SphereParams, (order_free, iterations): (bool, usize)) -> RegionResolver {
    RegionResolver::new(params, ResolverConfig { order_free, iterations, ..ResolverConfig::default() })
}

fn name((order_free, passes): (bool, usize)) -> String {
    format!("{} {passes:2} passes", if order_free { "order-free" } else { "today     " })
}

/// Worst and mean overlap now, in percent of a diameter.
fn overlap(world: &World, diameter: i32) -> (f64, f64) {
    let report = measure_penetration::<Sand>(world, diameter).unwrap();
    let percent = 100.0 / f64::from(diameter);
    (report.max * percent, report.total / report.overlapping_pairs.max(1) as f64 * percent)
}

#[test]
#[ignore = "measurement"]
fn measure_silo_piles() {
    for layers in [10, 50, 200] {
        println!("silo 12 x 12 x {layers}, 3 different piles each, 1,500 ticks");
        for solver in SOLVERS {
            for jitter in [250, 300, 350] {
                let mut world = keyed_world(&jittered_grains(12, 12, layers, jitter), 1);
                let mut resolver = resolver(params(14 * DIAMETER / 2), solver);
                let (mut worst, mut asleep_at, mut time) = (0.0f64, None, 0.0);
                let mut awake = 0;
                for tick in 1..=1_500 {
                    let started = Instant::now();
                    let stats = run_tick(&mut world, &mut resolver);
                    if tick <= 100 {
                        time += started.elapsed().as_secs_f64() * 10.0;
                    }
                    if tick % 5 == 0 {
                        worst = worst.max(overlap(&world, DIAMETER).0);
                    }
                    awake = stats.grains - stats.asleep;
                    if asleep_at.is_none() && awake * 20 <= stats.grains {
                        asleep_at = Some(tick);
                    }
                }
                let (end, mean) = overlap(&world, DIAMETER);
                println!("  {} | worst overlap {worst:4.1}% | at the end worst {end:4.1}% mean {mean:.2}% | 95% asleep at tick {asleep_at:?}, {awake} awake at the end | {time:.2} ms/tick while settling", name(solver));
            }
        }
    }
}

/// A square pyramid, every grain in the dip of four below, on an open floor.
fn pyramid(base: i32) -> Vec<(Key, Pos)> {
    let mut grains = Vec::new();
    let rise = (f64::from(DIAMETER) / 2f64.sqrt()).ceil() as i32;
    for layer in 0..base {
        let side = base - layer;
        for i in 0..side * side {
            let at = |n: i32| (2 * n + 1 - side) * DIAMETER / 2;
            let pos = Pos { x: at(i % side), y: DIAMETER / 2 + layer * rise, z: at(i / side) };
            grains.push((Key(grains.len() as u64), pos));
        }
    }
    grains
}

#[test]
#[ignore = "measurement"]
fn measure_open_heaps() {
    for (what, grains) in [("pyramid, 10 layers", pyramid(10)), ("loose block 12 x 12 x 20", jittered_grains(12, 12, 20, 300))] {
        for sleep in [SleepParams::OFF, SleepParams::for_diameter(DIAMETER)] {
            println!("{what}, open floor, sleeping {}", if sleep == SleepParams::OFF { "off" } else { "on" });
            for solver in SOLVERS {
                let mut world = keyed_world(&grains, 1);
                let mut resolver = resolver(SphereParams { sleep, ..params(1_000 * DIAMETER) }, solver);
                let mut line = String::new();
                for tick in 1..=2_000 {
                    run_tick(&mut world, &mut resolver);
                    if [100, 500, 2_000].contains(&tick) {
                        let states = states_by_entity(&world);
                        let top = states.iter().map(|s| s.1.y).max().unwrap() - DIAMETER / 2;
                        line += &format!(" | tick {tick}: height {:.1} D, worst overlap {:.1}%", f64::from(top) / f64::from(DIAMETER), overlap(&world, DIAMETER).0);
                    }
                }
                println!("  {}{line}", name(solver));
            }
        }
    }
}

/// How much of its momentum the car queue keeps after one hit (no damping).
#[test]
#[ignore = "measurement"]
fn measure_momentum() {
    println!("momentum of 40 cars after one hit, percent of before");
    for solver in SOLVERS {
        let mut world = World::new();
        for (key, pos, vel) in cars() {
            spawn!(world, key, pos, vel);
        }
        let mut resolver = resolver(SphereParams { linear_damping: 1.0, ..car_params() }, solver);
        let momentum = |world: &World| states_by_entity(world).iter().map(|s| f64::from(s.2.x)).sum::<f64>();
        let (before, mut since, mut line) = (momentum(&world), None, String::new());
        for tick in 0..200 {
            run_tick(&mut world, &mut resolver);
            if since.is_none() && states_by_entity(&world)[1].2.x != 0 {
                since = Some(tick);
            }
            if since.is_some_and(|hit| [0, 5, 20, 100].contains(&(tick - hit))) {
                line += &format!(" | {} ticks later {:.0}%, worst overlap {:.1}%", tick - since.unwrap(), 100.0 * momentum(&world) / before, overlap(&world, CAR).0);
            }
        }
        println!("  {}{line}", name(solver));
    }
}

/// How far the rear car squeezes the queue while it pushes at full speed.
#[test]
#[ignore = "measurement"]
fn measure_pushed_queue() {
    println!("40 cars, the rear car pushing at 20 m/s for {PUSH_TICKS} ticks: worst overlap of two cars");
    for solver in SOLVERS {
        let mut world = World::new();
        for (key, pos, vel) in cars() {
            spawn!(world, key, pos, vel);
        }
        let mut resolver = resolver(car_params(), solver);
        let mut line = String::new();
        for tick in 1..=PUSH_TICKS {
            drive_rear_car(&mut world);
            run_tick(&mut world, &mut resolver);
            if tick % 90 == 0 {
                let front = states_by_entity(&world).iter().map(|s| s.1.x).max().unwrap();
                line += &format!(" | tick {tick}: {:.1}%, front car at {} m", overlap(&world, CAR).0, front / 100_000);
            }
        }
        println!("  {}{line}", name(solver));
    }
}

fn drive_rear_car(world: &mut World) {
    let rear = states_by_entity(world).iter().map(|s| s.1.x).min().unwrap();
    move_all(world, |p, v| (p, if p.x == rear { Vel { x: RAM_SPEED, ..v } } else { v }));
}

#[test]
#[ignore = "measurement"]
fn measure_time_on_a_big_pile() {
    for sleep in [SleepParams::OFF, SleepParams::for_diameter(DIAMETER)] {
        println!("100,000 grains (50 x 50 x 40), sleeping {}", if sleep == SleepParams::OFF { "off" } else { "on" });
        for solver in SOLVERS {
            let mut world = keyed_world(&jittered_grains(50, 50, 40, 300), 1);
            let mut resolver = resolver(SphereParams { sleep, ..params(52 * DIAMETER / 2) }, solver);
            let mut line = String::new();
            let mut times = Vec::new();
            for tick in 1..=600 {
                let started = Instant::now();
                let stats = run_tick(&mut world, &mut resolver);
                times.push(started.elapsed().as_secs_f64() * 1e3);
                if tick % 200 == 0 {
                    let mut last = times.split_off(times.len() - 50);
                    last.sort_by(f64::total_cmp);
                    line += &format!(" | tick {tick}: {:.1} ms, {} asleep", last[25], stats.asleep);
                }
            }
            println!("  {}{line}", name(solver));
        }
    }
}

/// A stacked, sleeping pile: the cost of a tick at rest, then its floor goes.
#[test]
#[ignore = "measurement"]
fn measure_sleeping_pile_and_floor_drop() {
    println!("50 x 50 x 40 stacked grains, asleep; then the floor drops 400 diameters");
    for solver in [SOLVERS[0], SOLVERS[1]] {
        let mut world = keyed_world(&jittered_grains(50, 50, 40, 0), 1);
        let mut params = params(50 * DIAMETER / 2);
        let mut resolver = resolver(params, solver);
        let mut stats = run_tick(&mut world, &mut resolver);
        for _ in 0..150 {
            stats = run_tick(&mut world, &mut resolver);
        }
        let started = Instant::now();
        for _ in 0..20 {
            run_tick(&mut world, &mut resolver);
        }
        let rest_ms = started.elapsed().as_secs_f64() * 50.0;
        params.walls.min[1] -= 400 * DIAMETER;
        resolver.set_params(params);
        let mut line = String::new();
        for tick in 1..=100 {
            run_tick(&mut world, &mut resolver);
            if [10, 50, 100].contains(&tick) {
                let mut falling: Vec<i32> = states_by_entity(&world).iter().map(|s| -i32::from(s.2.y)).collect();
                falling.sort_unstable();
                let free = tick * -i32::from(GRAVITY);
                line += &format!(" | {tick} ticks later the median grain falls at {}% of free fall", 100 * falling[falling.len() / 2] / free);
            }
        }
        println!("  {}: {} of {} asleep, {rest_ms:.1} ms/tick at rest{line}", name(solver), stats.asleep, stats.grains);
    }
}
