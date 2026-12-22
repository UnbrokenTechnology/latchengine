//! ms per tick of the region resolver at 100k and 1M grains, falling and
//! settled, on 1 thread and on all threads.
//!
//! `cargo run --release -p latch_core --example region_resolver_bench [grains...]`
//! (default 100000 1000000). Scenes: "falling" is a cubic lattice spaced two
//! diameters apart, high above the floor (no contacts yet); "settled" is a
//! silo of touching grains filling its box (a jammed, resting pile), with
//! sleeping off ("SettledAwake") and on ("Settled"). Each
//! scene runs warm-up ticks, then 6 timed ticks of the whole collision step.
//!
//! EXPERIMENT (docs/float-inside.md): `--kernels fixed,f32,f64` runs each
//! case once per kernel, `--threads 1,2,0` chooses the thread counts (0 =
//! every core), `--repeats 3` builds and runs each case that often,
//! `--scenes falling,awake,settled`. Each `KERNEL` line has the fastest and
//! the middle repeat, the state hash after the last tick (the run stops if
//! thread counts or repeats disagree), the worst overlap left, and how far
//! the grains are from where the whole-number kernel put them.

#[path = "../tests/common/mod.rs"]
mod common;

use common::limits_scene::{params_for, spawn_silo};
use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{measure_penetration, Kernel, PenetrationReport, RegionResolver, ResolverConfig, SleepParams, SphereParams};
use latch_core::ecs::World;
use std::time::{Duration, Instant};

const TIMED_TICKS: usize = 6;

struct Options {
    grains: Vec<usize>,
    kernels: Vec<Kernel>,
    threads: Vec<usize>,
    scenes: Vec<Scene>,
    repeats: usize,
}

fn options() -> Options {
    let all_threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut o = Options {
        grains: Vec::new(),
        kernels: vec![Kernel::Fixed, Kernel::F32, Kernel::F64],
        threads: vec![1, all_threads],
        scenes: vec![Scene::Falling, Scene::SettledAwake, Scene::Settled],
        repeats: 1,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut list = || args.next().unwrap_or_default().split(',').map(str::to_owned).collect::<Vec<_>>();
        match arg.as_str() {
            "--kernels" => {
                o.kernels = list()
                    .iter()
                    .map(|k| match k.as_str() {
                        "fixed" => Kernel::Fixed,
                        "f32" => Kernel::F32,
                        "f64" => Kernel::F64,
                        other => panic!("unknown kernel {other}"),
                    })
                    .collect()
            }
            "--threads" => {
                o.threads = list().iter().map(|t| t.parse().expect("thread count")).map(|t| if t == 0 { all_threads } else { t }).collect()
            }
            "--scenes" => {
                o.scenes = list()
                    .iter()
                    .map(|k| match k.as_str() {
                        "falling" => Scene::Falling,
                        "awake" => Scene::SettledAwake,
                        "settled" => Scene::Settled,
                        other => panic!("unknown scene {other}"),
                    })
                    .collect()
            }
            "--repeats" => o.repeats = list()[0].parse().expect("repeats"),
            n => o.grains.push(n.parse().expect("a grain count or an option")),
        }
    }
    if o.grains.is_empty() {
        o.grains = vec![100_000, 1_000_000];
    }
    o
}

fn main() {
    let o = options();
    println!("KERNEL,grains,scene,kernel,threads,contacts,quiet_ms,median_ms,regions,asleep_pct,hash,worst_overlap_pct,overlapping_pairs,moved_grains_vs_fixed,mean_apart_units,worst_apart_units");
    for &n in &o.grains {
        for &scene in &o.scenes {
            let mut fixed: Option<Vec<(u32, Pos, Vel)>> = None;
            for &kernel in &o.kernels {
                let mut hashes = Vec::new();
                for &threads in &o.threads {
                    let mut runs: Vec<Run> = (0..o.repeats).map(|_| bench(n, scene, threads, kernel)).collect();
                    runs.sort_by(|a, b| a.ms.total_cmp(&b.ms));
                    let (quiet, median) = (&runs[0], &runs[runs.len() / 2]);
                    assert!(runs.iter().all(|r| r.hash == quiet.hash), "{n} {scene:?} {kernel:?} {threads}: repeats differ");
                    hashes.push(quiet.hash);
                    if kernel == Kernel::Fixed && fixed.is_none() {
                        fixed = Some(quiet.states.clone());
                    }
                    let apart = fixed.as_ref().map_or((0, 0.0, 0.0), |f| apart(f, &quiet.states));
                    println!(
                        "KERNEL,{n},{scene:?},{kernel:?},{threads},{},{:.3},{:.3},{},{:.1},{:016x},{:.2},{},{},{:.3},{:.1}",
                        quiet.contacts,
                        quiet.ms,
                        median.ms,
                        quiet.regions,
                        100.0 * quiet.asleep,
                        quiet.hash,
                        100.0 * quiet.overlap.max / f64::from(DIAMETER),
                        quiet.overlap.overlapping_pairs,
                        apart.0,
                        apart.1,
                        apart.2,
                    );
                }
                assert!(hashes.windows(2).all(|w| w[0] == w[1]), "{n} {scene:?} {kernel:?}: thread counts differ: {hashes:x?}");
            }
        }
    }
}

/// Grains not at the same place in the two worlds, the mean distance between
/// the two places of a grain (over all grains) and the largest, in units.
fn apart(a: &[(u32, Pos, Vel)], b: &[(u32, Pos, Vel)]) -> (usize, f64, f64) {
    let (mut moved, mut sum, mut worst) = (0, 0.0, 0.0f64);
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.0, y.0);
        let d = [x.1.x - y.1.x, x.1.y - y.1.y, x.1.z - y.1.z].map(f64::from);
        let far = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        moved += usize::from(far > 0.0);
        sum += far;
        worst = worst.max(far);
    }
    (moved, sum / a.len().max(1) as f64, worst)
}

struct Run {
    ms: f64,
    contacts: u64,
    regions: usize,
    asleep: f64,
    hash: u64,
    overlap: PenetrationReport,
    states: Vec<(u32, Pos, Vel)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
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

fn bench(n: usize, scene: Scene, threads: usize, kernel: Kernel) -> Run {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut world = World::new();
        let params = scene.build(n, &mut world);
        let mut resolver = RegionResolver::new(params, ResolverConfig { kernel, ..ResolverConfig::default() });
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
        Run {
            ms: elapsed.as_secs_f64() * 1e3 / TIMED_TICKS as f64,
            contacts: contacts / TIMED_TICKS as u64,
            regions,
            asleep,
            hash: state_hash(&world),
            overlap: measure_penetration::<Sand>(&world, DIAMETER).unwrap(),
            states: states_by_entity(&world),
        }
    })
}
