//! Physics cost: ms per tick by scene and body count, where a tick's time
//! goes, and what rollback adds. How to run it and how to read the lines it
//! prints: `docs/perf/README.md`.
//!
//! ```text
//! cargo run --release -p latch_core --example physics_bench -- curve
//! cargo run --release -p latch_core --example physics_bench --features tick_profile -- profile
//! cargo run --release -p latch_core --example physics_bench -- rollback
//! ```
//!
//! Options (all modes): `--scenes pile,mixed,slide,logs,sparse,strewn`
//! `--sizes 100,1000,5000,20000,100000` `--threads 1,0` (0 = every core)
//! `--ticks 50` `--repeats 3` `--solvers order_free,default`
//! `--order shuffled|spatial` `--iterations 10` `--reach 16`.
//!
//! Every scene is warmed up once with the order-free solver on every core;
//! each measurement then starts from that same state, so the same ticks
//! are timed on any thread count and in every repeat (the solver gives the
//! same bits, which the run checks by hash).

#[path = "../../tests/common/mod.rs"]
mod common;

mod alloc;
mod scenes;

use common::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{
    DistanceLink, RegionResolver, ResolverConfig, ResolverStats, SleepParams, SphereBody,
};
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{
    History, Key, Schedule, Simulation, System, TickInputs, ROLLBACK_TICKS,
};
use latch_core::Game;
use scenes::{Order, Scene};
use std::time::Instant;

#[global_allocator]
static ALLOCATOR: alloc::Counting = alloc::Counting;

/// Ticks run and thrown away at the start of every measurement.
const SKIP: usize = 3;

struct Options {
    mode: String,
    scenes: Vec<String>,
    sizes: Vec<usize>,
    threads: Vec<usize>,
    ticks: usize,
    repeats: usize,
    solvers: Vec<String>,
    order: Order,
    iterations: usize,
    reach: usize,
}

fn options() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let defaults = ResolverConfig::default();
    let mut o = Options {
        mode: args.first().cloned().unwrap_or_else(|| "curve".into()),
        scenes: scenes::NAMES.iter().map(|s| s.to_string()).collect(),
        sizes: vec![100, 1_000, 5_000, 20_000, 100_000],
        threads: vec![1, 0],
        ticks: 50,
        repeats: 3,
        solvers: vec!["order_free".into(), "default".into()],
        order: Order::Shuffled,
        iterations: defaults.iterations,
        reach: defaults.impact_reach,
    };
    let list = |v: &str| v.split(',').map(str::to_string).collect::<Vec<_>>();
    let numbers = |v: &str| {
        v.split(',')
            .map(|n| n.parse().expect("a number"))
            .collect::<Vec<usize>>()
    };
    let mut rest = args.iter().skip(1);
    while let Some(name) = rest.next() {
        let value = rest
            .next()
            .unwrap_or_else(|| panic!("{name} needs a value"));
        match name.as_str() {
            "--scenes" => o.scenes = list(value),
            "--sizes" => o.sizes = numbers(value),
            "--threads" => o.threads = numbers(value),
            "--ticks" => o.ticks = value.parse().unwrap(),
            "--repeats" => o.repeats = value.parse().unwrap(),
            "--solvers" => o.solvers = list(value),
            "--order" => {
                o.order = if value == "spatial" {
                    Order::Spatial
                } else {
                    Order::Shuffled
                }
            }
            "--iterations" => o.iterations = value.parse().unwrap(),
            "--reach" => o.reach = value.parse().unwrap(),
            other => panic!("unknown option {other}"),
        }
    }
    o
}

fn config(solver: &str, o: &Options) -> ResolverConfig {
    ResolverConfig {
        order_free: solver == "order_free",
        // EXPERIMENT: "default_f32" and "default_f64" are the default solver
        // with floats inside its sweeps (docs/float-inside.md).
        kernel: match solver {
            "default_f32" => latch_core::collision::Kernel::F32,
            "default_f64" => latch_core::collision::Kernel::F64,
            _ => latch_core::collision::Kernel::Fixed,
        },
        iterations: o.iterations,
        impact_reach: o.reach,
        ..ResolverConfig::default()
    }
}

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        0.0
    } else {
        v[v.len() / 2]
    }
}

fn top(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

fn low(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}

/// Run the scene's warm-up with the order-free solver at its defaults on
/// every core, and keep the state. Returns the ticks run.
fn warm(scene: &mut Scene) -> usize {
    let mut world = scene.world(Order::Shuffled);
    let mut resolver = RegionResolver::new(
        scene.params,
        ResolverConfig {
            order_free: true,
            ..ResolverConfig::default()
        },
    );
    let mut ran = 0;
    while ran < scene.warm {
        let stats = resolver.run::<Sand>(&mut world).unwrap();
        world.swap_buffers();
        ran += 1;
        if scene
            .until_asleep
            .is_some_and(|share| stats.asleep as f64 >= share * scene.items.len() as f64)
        {
            break;
        }
    }
    scene.capture(&world);
    ran
}

/// The measured cases of a scene: the warmed state, and for the pile also
/// the same state held awake (sleeping off, rest counters at zero).
fn cases(scene: Scene) -> Vec<(String, Scene)> {
    if scene.name != "pile" {
        return vec![(scene.name.to_string(), scene)];
    }
    let mut awake = scene.clone();
    awake.params.sleep = SleepParams::OFF;
    awake.items.iter_mut().for_each(|i| i.vel.rest = 0);
    vec![("pile_asleep".into(), scene), ("pile_awake".into(), awake)]
}

/// Build and warm every scene and size asked for, and call `each` per case.
fn for_each_case(o: &Options, mut each: impl FnMut(&str, usize, &Scene)) {
    for name in &o.scenes {
        for &n in &o.sizes {
            let start = Instant::now();
            let mut scene = scenes::build(name, n);
            let built = ms(start);
            let start = Instant::now();
            let ran = warm(&mut scene);
            println!(
                "# {name} {n}: built in {built:.0} ms, warmed {ran} ticks in {:.0} ms",
                ms(start)
            );
            for (label, case) in cases(scene) {
                each(&label, n, &case);
            }
        }
    }
}

struct Timed {
    /// ms of every measured tick, per repeat.
    samples: Vec<Vec<f64>>,
    stats: ResolverStats,
    hash: u64,
    speed: f64,
    alloc_calls: f64,
    alloc_bytes: f64,
}

/// `repeats` runs of `SKIP + ticks` ticks from the case's state.
fn time_ticks(case: &Scene, config: ResolverConfig, o: &Options) -> Timed {
    let mut out = Timed {
        samples: Vec::new(),
        stats: ResolverStats::default(),
        hash: 0,
        speed: 0.0,
        alloc_calls: 0.0,
        alloc_bytes: 0.0,
    };
    for repeat in 0..o.repeats {
        let mut world = case.world(o.order);
        let mut resolver = RegionResolver::new(case.params, config);
        let mut samples = Vec::with_capacity(o.ticks);
        let mut asked = (0, 0);
        for tick in 0..SKIP + o.ticks {
            if tick == SKIP {
                asked = alloc::so_far();
            }
            let start = Instant::now();
            out.stats = resolver.run::<Sand>(&mut world).unwrap();
            world.swap_buffers();
            if tick >= SKIP {
                samples.push(ms(start));
            }
        }
        let now = alloc::so_far();
        out.alloc_calls = (now.0 - asked.0) as f64 / o.ticks as f64;
        out.alloc_bytes = (now.1 - asked.1) as f64 / o.ticks as f64;
        let (hash, speed) = scenes::state_hash(&world);
        assert!(
            repeat == 0 || hash == out.hash,
            "a repeat ended in another state"
        );
        (out.hash, out.speed) = (hash, speed);
        out.samples.push(samples);
    }
    out
}

/// Per measured tick: the fastest, the middle and the slowest repeat.
fn per_tick(samples: &[Vec<f64>]) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let ticks = samples[0].len();
    let column = |t: usize| samples.iter().map(|s| s[t]).collect::<Vec<f64>>();
    (
        (0..ticks).map(|t| low(&column(t))).collect(),
        (0..ticks).map(|t| median(column(t))).collect(),
        (0..ticks).map(|t| top(&column(t))).collect(),
    )
}

fn curve(o: &Options) {
    println!("CURVE,scene,bodies,solver,threads,order,iterations,reach,links,pairs,asleep,speed,median_ms,p95_ms,worst_ms,worst_tick_ms,quiet_ms,noise_pct,alloc_kb_per_tick,allocs_per_tick,hash");
    let pools: Vec<rayon::ThreadPool> = o.threads.iter().map(|&t| pool(t)).collect();
    for_each_case(o, |label, n, case| {
        for solver in &o.solvers {
            if solver.starts_with("default") && !case.plain() {
                continue;
            }
            let mut hashes = Vec::new();
            for pool in &pools {
                let timed = pool.install(|| time_ticks(case, config(solver, o), o));
                let (lo, mid, hi) = per_tick(&timed.samples);
                let mut all: Vec<f64> = timed.samples.concat();
                all.sort_by(f64::total_cmp);
                let noise = median(
                    lo.iter()
                        .zip(&hi)
                        .map(|(l, h)| 100.0 * (h - l) / l)
                        .collect(),
                );
                println!(
                    "CURVE,{label},{n},{solver},{},{:?},{},{},{},{},{},{:.0},{:.4},{:.4},{:.4},{:.4},{:.4},{:.1},{:.1},{:.0},{:016x}",
                    pool.current_num_threads(),
                    o.order,
                    o.iterations,
                    o.reach,
                    case.links.len(),
                    timed.stats.contacts,
                    timed.stats.asleep,
                    timed.speed,
                    median(mid),
                    all[(all.len() * 95 / 100).min(all.len() - 1)],
                    top(&all),
                    top(&lo),
                    median(lo.clone()),
                    noise,
                    timed.alloc_bytes / 1024.0,
                    timed.alloc_calls,
                    timed.hash
                );
                hashes.push(timed.hash);
            }
            assert!(
                hashes.windows(2).all(|w| w[0] == w[1]),
                "{label} {n} {solver}: the thread count changed the result"
            );
        }
    });
}

#[cfg(not(feature = "tick_profile"))]
fn profile(_: &Options) {
    panic!("the profile needs: --features tick_profile");
}

#[cfg(feature = "tick_profile")]
fn profile(o: &Options) {
    use latch_core::collision::tick_profile::{self as tp, TickProfile};
    println!(
        "SIZES,body_bytes,{},pass_state_bytes,{},press_bytes,{},grain_motion_bytes,{}",
        tp::BODY_BYTES,
        tp::PASS_STATE_BYTES,
        tp::PRESS_BYTES,
        tp::GRAIN_MOTION_BYTES
    );
    println!("PROFILE,scene,bodies,threads,order,iterations,reach,pairs,moving,still,total_ms,gather_ms,links_ms,still_scan_ms,pairs_ms,solve_ms,wake_ms,finish_ms,stats_ms,write_back_ms,drop_ms,solve_setup_ms,solve_estimate_ms,solve_first_last_ms,solve_middle_ms");
    let pools: Vec<rayon::ThreadPool> = o.threads.iter().map(|&t| pool(t)).collect();
    let fields: [fn(&TickProfile) -> u64; 15] = [
        TickProfile::total_ns,
        |p| p.gather_ns,
        |p| p.links_ns,
        |p| p.still_scan_ns,
        |p| p.pairs_ns,
        |p| p.solve_ns,
        |p| p.wake_ns,
        |p| p.finish_ns,
        |p| p.stats_ns,
        |p| p.write_back_ns,
        |p| p.drop_ns,
        |p| p.solve_setup_ns,
        |p| p.solve_estimate_ns,
        |p| p.solve_first_last_ns,
        |p| p.solve_middle_ns,
    ];
    for_each_case(o, |label, n, case| {
        let config = config("order_free", o);
        // The timed copy of the tick must give the engine's bits.
        let (mut plain, mut timed) = (case.world(o.order), case.world(o.order));
        RegionResolver::new(case.params, config)
            .run::<Sand>(&mut plain)
            .unwrap();
        tp::profiled_tick::<Sand>(&mut timed, &case.params, &config, true).unwrap();
        plain.swap_buffers();
        timed.swap_buffers();
        assert_eq!(
            scenes::state_hash(&plain).0,
            scenes::state_hash(&timed).0,
            "{label} {n}: the timed tick is not the engine's tick"
        );
        for pool in &pools {
            let runs: Vec<Vec<TickProfile>> = (0..o.repeats)
                .map(|_| {
                    pool.install(|| {
                        let mut world = case.world(o.order);
                        let mut ticks = Vec::new();
                        for tick in 0..SKIP + o.ticks {
                            let (_, p) =
                                tp::profiled_tick::<Sand>(&mut world, &case.params, &config, true)
                                    .unwrap();
                            world.swap_buffers();
                            if tick >= SKIP {
                                ticks.push(p);
                            }
                        }
                        ticks
                    })
                })
                .collect();
            let last = runs[0][o.ticks - 1];
            let mut line = format!(
                "PROFILE,{label},{n},{},{:?},{},{},{},{},{}",
                pool.current_num_threads(),
                o.order,
                o.iterations,
                o.reach,
                last.pairs,
                last.moving,
                last.still
            );
            for field in fields {
                // Fastest repeat of each tick, then the middle tick.
                let quiet = (0..o.ticks)
                    .map(|t| {
                        low(&runs
                            .iter()
                            .map(|r| field(&r[t]) as f64 / 1e6)
                            .collect::<Vec<_>>())
                    })
                    .collect();
                line += &format!(",{:.4}", median(quiet));
            }
            println!("{line}");
        }
    });
}

fn schedule(case: &Scene, config: ResolverConfig) -> Schedule {
    let mut resolver = RegionResolver::new(case.params, config);
    Schedule::build(vec![System::new("collision")
        .reads::<Key>()
        .writes::<Pos>()
        .writes::<Vel>()
        .looks_up::<Pos>()
        .looks_up::<Vel>()
        .looks_up::<SphereBody>()
        .looks_up::<DistanceLink>()
        .run_world_with_copies(move |world, copies, _| {
            resolver.run_with_copies::<Sand>(world, copies)?;
            Ok(())
        })])
    .unwrap()
}

fn simulation(case: &Scene, config: ResolverConfig, order: Order) -> Simulation {
    let mut sim = Simulation::new(schedule(case, config), 1);
    for i in case.row_order(order) {
        let item = case.items[i];
        let builder = EntityBuilder::new().with(item.pos).with(item.vel);
        sim.spawn(
            item.key,
            match item.body {
                Some(body) => builder.with(body),
                None => builder,
            },
        )
        .unwrap();
    }
    for &(key, link) in &case.links {
        sim.spawn(key, EntityBuilder::new().with(link)).unwrap();
    }
    sim
}

/// What rollback adds to the physics tick, through `Game` as a game runs it:
/// keeping a tick, going back, and a step that first runs 1 to 16 ticks again.
fn rollback(o: &Options) {
    println!("ROLLBACK,scene,bodies,threads,tick_ms,step_ms,keep_ms,kept_kb_per_tick,history_mb,back1_ms,back16_ms,late1_ms,late2_ms,late4_ms,late8_ms,late16_ms");
    let pools: Vec<rayon::ThreadPool> = o.threads.iter().map(|&t| pool(t)).collect();
    let depth = ROLLBACK_TICKS as usize;
    for_each_case(o, |label, n, case| {
        let config = config("order_free", o);
        for pool in &pools {
            pool.install(|| {
                let none = TickInputs::new();
                // The tick alone, then with a history kept by hand.
                let mut sim = simulation(case, config, o.order);
                let mut ticks = Vec::new();
                for tick in 0..SKIP + o.ticks {
                    let start = Instant::now();
                    sim.tick(&none).unwrap();
                    if tick >= SKIP {
                        ticks.push(ms(start));
                    }
                }
                let mut sim = simulation(case, config, o.order);
                let mut history = History::new();
                let mut keeps = Vec::new();
                let mut kept = 0;
                for tick in 0..SKIP + depth + 4 {
                    let start = Instant::now();
                    history.record(&sim);
                    if tick >= SKIP {
                        keeps.push(ms(start));
                        kept = history.last_record().0;
                    }
                    sim.tick(&none).unwrap();
                }
                let history_mb = history.byte_len() as f64 / (1 << 20) as f64;
                let (mut back1, mut back16) = (Vec::new(), Vec::new());
                for _ in 0..3 {
                    let newest = history.newest().unwrap();
                    let start = Instant::now();
                    history.rewind(&mut sim, newest).unwrap();
                    back1.push(ms(start));
                    history.record(&sim);
                    sim.tick(&none).unwrap();
                    let oldest = history.oldest().unwrap();
                    let start = Instant::now();
                    history.rewind(&mut sim, oldest).unwrap();
                    back16.push(ms(start));
                    for _ in 0..depth {
                        history.record(&sim);
                        sim.tick(&none).unwrap();
                    }
                }
                // Through the game: steps on time, then steps that run again first.
                let mut game = Game::from_simulation(simulation(case, config, o.order));
                let mut steps = Vec::new();
                for tick in 0..SKIP + depth.max(o.ticks) {
                    let start = Instant::now();
                    game.step().unwrap();
                    if tick >= SKIP {
                        steps.push(ms(start));
                    }
                }
                let late: Vec<f64> = [1u64, 2, 4, 8, 16]
                    .iter()
                    .map(|&back| {
                        let rounds = (0..3).map(|_| {
                            game.rerun_from(game.next_tick() - back).unwrap();
                            let start = Instant::now();
                            game.step().unwrap();
                            ms(start)
                        });
                        median(rounds.collect())
                    })
                    .collect();
                println!(
                    "ROLLBACK,{label},{n},{},{:.4},{:.4},{:.4},{:.1},{:.2},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4}",
                    rayon::current_num_threads(),
                    median(ticks),
                    median(steps),
                    median(keeps),
                    kept as f64 / 1024.0,
                    history_mb,
                    median(back1),
                    median(back16),
                    late[0],
                    late[1],
                    late[2],
                    late[3],
                    late[4]
                );
            });
        }
    });
}

fn main() {
    let o = options();
    println!(
        "# physics_bench {}: {} logical cores, {} {}, ticks {} x repeats {}",
        o.mode,
        std::thread::available_parallelism().map_or(1, |n| n.get()),
        std::env::consts::OS,
        std::env::consts::ARCH,
        o.ticks,
        o.repeats
    );
    match o.mode.as_str() {
        "curve" => curve(&o),
        "profile" => profile(&o),
        "rollback" => rollback(&o),
        other => panic!("unknown mode {other}: curve, profile or rollback"),
    }
}
