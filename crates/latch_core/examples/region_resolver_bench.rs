//! ms per tick of the region resolver at 100k and 1M grains, falling and
//! settled, on 1 thread and on all threads.
//!
//! `cargo run --release -p latch_core --example region_resolver_bench [grains...]`
//! (default 100000 1000000). Scenes: "falling" is a cubic lattice spaced two
//! diameters apart, high above the floor (no contacts yet); "settled" is a
//! silo of touching grains filling its box (a jammed, resting pile), with
//! sleeping off ("SettledAwake") and on ("Settled"). Each
//! scene runs warm-up ticks, then 6 timed ticks of the whole collision step.

#[path = "../tests/common/mod.rs"]
mod common;

use common::limits_scene::{params_for, spawn_silo};
use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{RegionResolver, ResolverConfig, SleepParams, SphereParams};
use latch_core::ecs::World;
use std::time::{Duration, Instant};

const TIMED_TICKS: usize = 6;

fn main() {
    let grains: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let grains = if grains.is_empty() { vec![100_000, 1_000_000] } else { grains };
    let all_threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!("{:>9} {:<13} {:>7} {:>10} {:>10} {:>8} {:>7}", "grains", "scene", "threads", "contacts", "ms/tick", "regions", "asleep");
    for &n in &grains {
        for scene in [Scene::Falling, Scene::SettledAwake, Scene::Settled] {
            for threads in [1, all_threads] {
                bench(n, scene, threads);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Scene {
    Falling,
    /// Settled with sleeping off.
    SettledAwake,
    Settled,
}

impl Scene {
    fn build(self, n: usize, world: &mut World) -> SphereParams {
        let cols = ((n as f64).cbrt().round() as usize).max(1);
        match self {
            Scene::Falling => params(spawn_falling(world, n, cols)),
            Scene::Settled => params_for(DIAMETER, spawn_silo(world, DIAMETER, cols, n.div_ceil(cols * cols))),
            Scene::SettledAwake => SphereParams { sleep: SleepParams::OFF, ..Scene::Settled.build(n, world) },
        }
    }

    fn warm_up(self) -> usize {
        match self {
            Scene::Falling => 10,
            Scene::Settled | Scene::SettledAwake => 60,
        }
    }
}

/// A cubic lattice two diameters apart, starting 400 diameters up.
fn spawn_falling(world: &mut World, n: usize, cols: usize) -> i32 {
    let s = 2 * DIAMETER;
    let half = cols as i32 * s / 2;
    for i in 0..n {
        let (layer, rest) = ((i / (cols * cols)) as i32, i % (cols * cols));
        let (row, col) = ((rest / cols) as i32, (rest % cols) as i32);
        let pos = Pos { x: -half + s / 2 + col * s, y: 400 * DIAMETER + layer * s, z: -half + s / 2 + row * s };
        latch_core::spawn!(world, pos, Vel::ZERO);
    }
    half + DIAMETER
}

fn bench(n: usize, scene: Scene, threads: usize) {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut world = World::new();
        let params = scene.build(n, &mut world);
        let mut resolver = RegionResolver::new(params, ResolverConfig::default());
        let (mut elapsed, mut contacts, mut regions, mut asleep) = (Duration::ZERO, 0, 0, 0.0);
        for tick in 0..scene.warm_up() + TIMED_TICKS {
            let started = Instant::now();
            let stats = run_tick(&mut world, &mut resolver);
            if tick >= scene.warm_up() {
                elapsed += started.elapsed();
                contacts += stats.contacts;
                regions = stats.regions;
                asleep = stats.asleep as f64 / stats.grains as f64;
            }
        }
        let ms = elapsed.as_secs_f64() * 1e3 / TIMED_TICKS as f64;
        let contacts = contacts / TIMED_TICKS as u64;
        println!("{n:>9} {:<13} {threads:>7} {contacts:>10} {ms:>10.2} {regions:>8} {:>6.1}%", format!("{scene:?}"), 100.0 * asleep);
    });
}
