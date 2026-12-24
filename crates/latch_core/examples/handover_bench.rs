//! What the hand-over from the server to its client costs per tick.
//!
//! `cargo run --release -p latch_core --example handover_bench [walkers...]`
//! (default 100000 and 1000000). The scene and systems are those of
//! `rollback_bench`: walkers of 44 bytes, of which 28 are written every
//! tick; a second scene adds as many props that no system writes.
//!
//! - "step": `Game::step` with rollback history, without a client;
//! - "step + publish": the same with `Game::publish` after every step, as
//!   the server does it. The difference is what a client costs the server;
//! - "show": `View::show` of every frame, on the client's thread.
//!
//! Medians and the slowest one in a hundred, after 20 warm-up ticks. The
//! two games take turns, each going first every other tick, so that both see
//! the same machine.

use latch_core::define_component;
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Key, Schedule, Simulation, StateFrame, System, View};
use latch_core::Game;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Pos {
    x: i32,
    y: i32,
}
define_component!(Pos, 8_201, "BenchPos");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Vel {
    x: i32,
    y: i32,
}
define_component!(Vel, 8_202, "BenchVel");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Thrust {
    x: i32,
    y: i32,
}
define_component!(Thrust, 8_203, "BenchThrust");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Health {
    hp: i32,
    max: i32,
}
define_component!(Health, 8_204, "BenchHealth");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Cooldown {
    left: i32,
}
define_component!(Cooldown, 8_205, "BenchCooldown");
latch_core::define_random_stream!(Regen, 2);

// The kernels, shared by both versions.
#[inline(always)]
fn steer(v: Vel, t: Thrust, p: Pos) -> Vel {
    let mut v = Vel {
        x: v.x + t.x - v.x / 16,
        y: v.y + t.y - v.y / 16,
    };
    if (p.x >= 20_000 && v.x > 0) || (p.x <= -20_000 && v.x < 0) {
        v.x = -v.x;
    }
    if (p.y >= 20_000 && v.y > 0) || (p.y <= -20_000 && v.y < 0) {
        v.y = -v.y;
    }
    v
}
#[inline(always)]
fn regen(h: Health, r: u64) -> Health {
    Health {
        hp: (h.hp + (r % 5) as i32 - 2).clamp(0, h.max),
        max: h.max,
    }
}
#[inline(always)]
fn cool(c: Cooldown) -> Cooldown {
    Cooldown {
        left: if c.left <= 0 { 30 } else { c.left - 1 },
    }
}
#[inline(always)]
fn advance(p: Pos, v: Vel) -> Pos {
    Pos {
        x: p.x + v.x,
        y: p.y + v.y,
    }
}

fn schedule() -> Schedule {
    Schedule::build(vec![
        System::new("steer")
            .reads::<Thrust>()
            .reads::<Pos>()
            .writes::<Vel>()
            .each(|c| {
                let (t, p, v) = (c.read::<Thrust>()?, c.read::<Pos>()?, c.write::<Vel>()?);
                for i in 0..c.len() {
                    v[i] = steer(v[i], t[i], p[i]);
                }
                Ok(())
            }),
        System::new("regen")
            .writes::<Health>()
            .rolls::<Regen>()
            .each(|c| {
                let (keys, h) = (c.keys()?, c.write::<Health>()?);
                let rolls = c.rolls::<Regen>()?;
                for i in 0..c.len() {
                    h[i] = regen(h[i], rolls.of(keys[i]).next_u64());
                }
                Ok(())
            }),
        System::new("cooldown").writes::<Cooldown>().each(|c| {
            for x in c.write::<Cooldown>()?.iter_mut() {
                *x = cool(*x);
            }
            Ok(())
        }),
        System::new("move")
            .reads::<Vel>()
            .writes::<Pos>()
            .each(|c| {
                let (v, p) = (c.read::<Vel>()?, c.write::<Pos>()?);
                for i in 0..c.len() {
                    p[i] = advance(p[i], v[i]);
                }
                Ok(())
            }),
    ])
    .expect("bench schedule")
}

fn walker(i: u64) -> EntityBuilder {
    let s = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    EntityBuilder::new()
        .with(Pos {
            x: (s % 40_000) as i32 - 20_000,
            y: ((s >> 20) % 40_000) as i32 - 20_000,
        })
        .with(Vel {
            x: (s >> 40) as i32 % 64,
            y: (s >> 48) as i32 % 64,
        })
        .with(Thrust {
            x: (i % 5) as i32 - 2,
            y: (i % 3) as i32 - 1,
        })
        .with(Health { hp: 50, max: 100 })
        .with(Cooldown {
            left: (i % 30) as i32,
        })
}

/// `walkers` walkers and `props` entities that no system writes.
fn sim(walkers: usize, props: usize) -> Simulation {
    let mut sim = Simulation::new(schedule(), 7);
    for i in 0..walkers as u64 {
        sim.spawn(Key(i), walker(i)).unwrap();
    }
    for i in 0..props as u64 {
        let prop = EntityBuilder::new()
            .with(Pos {
                x: i as i32,
                y: -(i as i32),
            })
            .with(Health { hp: 100, max: 100 });
        sim.spawn(Key(1 << 40 | i), prop).unwrap();
    }
    sim
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Median and 99th percentile.
fn spread(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[(v.len() * 99 / 100).min(v.len() - 1)])
}

fn case(walkers: usize, props: usize, threads: usize) {
    const TICKS: usize = 200;
    let mb = |bytes: usize| bytes as f64 / (1 << 20) as f64;
    let mut alone = Game::from_simulation(sim(walkers, props));
    let mut served = Game::from_simulation(sim(walkers, props));
    let mut view = View::new();
    // What a client that has stalled leaves waiting.
    let mut waiting: VecDeque<StateFrame> = VecDeque::new();
    let (mut step, mut with, mut publish, mut show) = (vec![], vec![], vec![], vec![]);
    let mut new_bytes = 0;
    for i in 0..TICKS + 20 {
        // Whoever steps first finds the caches full of the view: take turns.
        let mut plain = || {
            let start = Instant::now();
            alone.step().unwrap();
            ms(start.elapsed())
        };
        let mut plain_ms = if i % 2 == 0 { plain() } else { 0. };
        let start = Instant::now();
        served.step().unwrap();
        let stepped = Instant::now();
        let frame = served.publish();
        let published = Instant::now();
        if i % 2 == 1 {
            plain_ms = plain();
        }
        let before = Instant::now();
        view.show(&frame).unwrap();
        let shown = before.elapsed();
        if i >= 20 {
            step.push(plain_ms);
            with.push(ms(published - start));
            publish.push(ms(published - stepped));
            show.push(ms(shown));
        }
        if let Some(last) = waiting.back() {
            new_bytes = frame.bytes_beyond(last);
        }
        waiting.push_back(frame);
        if waiting.len() > 16 {
            waiting.pop_front();
        }
    }
    assert_eq!(
        view.state().state_hash(),
        alone.simulation().state_hash(),
        "the client must show the game"
    );
    let (step, with, publish, show) = (spread(step), spread(with), spread(publish), spread(show));
    println!(
        "\n{walkers} walkers, {props} props, {threads} thread{}",
        if threads == 1 { "" } else { "s" }
    );
    let line = |name: &str, (median, slow): (f64, f64)| {
        println!("  {name:<16} {median:>9.4} ms, slowest 1% from {slow:>9.4} ms");
    };
    line("step", step);
    line("step + publish", with);
    line("  of it publish", publish);
    line("show", show);
    println!(
        "  a client adds {:+.4} ms to a server tick; new per tick {:.2} MB; view {:.1} MB; history {:.1} MB",
        with.0 - step.0,
        mb(new_bytes),
        mb(waiting.back().map_or(0, StateFrame::byte_len)),
        mb(served.history().byte_len()),
    );
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![100_000, 1_000_000]
    } else {
        sizes
    };
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    for &n in &sizes {
        for threads in [1, all.min(8)] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                case(n, 0, threads);
                case(n, n, threads);
            });
        }
    }
}
