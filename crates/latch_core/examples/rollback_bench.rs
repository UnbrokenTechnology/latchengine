//! What rollback costs: keeping one tick of history, and running the last
//! 16 ticks again.
//!
//! `cargo run --release -p latch_core --example rollback_bench [walkers...]`
//! (default 100, 100000 and 1000000). The scene and systems are those of
//! `schedule_bench`: walkers of 44 bytes (Key, Pos, Vel, Thrust, Health,
//! Cooldown), of which the systems write 28 bytes every tick. A second
//! scene adds as many props (Key, Pos, Health: 24 bytes) that no system
//! writes.
//!
//! Three ways to keep the state before each tick, 16 deep:
//! - "save": `Simulation::save()` every tick (new buffers, every column);
//! - "copy": every column copied into buffers taken back from the frame
//!   that left the window;
//! - "share": the same, but a column not written since the last frame is
//!   shared with that frame (`History`, what `Game` uses).
//!
//! Then the worst case through `Game`: an intent for the oldest tick held,
//! so that the next step restores it and runs 16 ticks again plus the new
//! one. Medians over the measured ticks.

use latch_core::define_component;
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{
    History, Key, Schedule, Simulation, Snapshot, System, TickInputs, ROLLBACK_TICKS,
};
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

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Median ms of `tick` and of `keep` (called before each tick), after a
/// warm-up of 20 ticks.
fn measure(sim: &mut Simulation, ticks: usize, mut keep: impl FnMut(&Simulation)) -> (f64, f64) {
    let inputs = TickInputs::new();
    let (mut kept, mut ticked) = (Vec::new(), Vec::new());
    for i in 0..ticks + 20 {
        let start = Instant::now();
        keep(sim);
        let middle = Instant::now();
        sim.tick(&inputs).unwrap();
        if i >= 20 {
            kept.push(ms(middle - start));
            ticked.push(ms(middle.elapsed()));
        }
    }
    (median(ticked), median(kept))
}

fn case(walkers: usize, props: usize, threads: usize) {
    let ticks = if walkers <= 10_000 { 4_000 } else { 60 };
    let mb = |bytes: usize| bytes as f64 / (1 << 20) as f64;
    println!(
        "\n{walkers} walkers, {props} props, {threads} thread{}",
        if threads == 1 { "" } else { "s" }
    );

    let mut plain = sim(walkers, props);
    let (tick, _) = measure(&mut plain, ticks, |_| {});
    println!("  tick alone                      {tick:>9.4} ms");

    let mut s = sim(walkers, props);
    let mut saves: VecDeque<Snapshot> = VecDeque::new();
    let (_, save) = measure(&mut s, ticks, |sim| {
        saves.push_back(sim.save());
        if saves.len() > ROLLBACK_TICKS as usize {
            saves.pop_front();
        }
    });
    let save_bytes: usize = saves.iter().map(Snapshot::byte_len).sum();
    let start = Instant::now();
    s.restore(&saves[0]).unwrap();
    let save_back = ms(start.elapsed());
    println!(
        "  save:  keep one tick {save:>9.4} ms ({:>5.1}% of a tick), {:>9} bytes/tick, 16 ticks {:>8.2} MB, go back {save_back:.4} ms",
        100. * save / tick,
        saves[0].byte_len(),
        mb(save_bytes)
    );
    drop(saves);

    for (name, mut history) in [
        ("copy: ", History::new().copy_everything()),
        ("share:", History::new()),
    ] {
        let mut s = sim(walkers, props);
        let (_, keep) = measure(&mut s, ticks, |sim| history.record(sim));
        let (copied, shared) = history.last_record();
        let oldest = history.oldest().unwrap();
        let bytes = history.byte_len();
        let start = Instant::now();
        history.rewind(&mut s, oldest).unwrap();
        let back = ms(start.elapsed());
        println!(
            "  {name} keep one tick {keep:>9.4} ms ({:>5.1}% of a tick), {copied:>9} bytes/tick copied, {shared} shared, 16 ticks {:>8.2} MB, go back {back:.4} ms",
            100. * keep / tick,
            mb(bytes)
        );
    }

    // Through the game loop: a step with every intent on time, then the
    // worst case.
    let mut game = Game::from_simulation(sim(walkers, props));
    let mut steps = Vec::new();
    for i in 0..ticks + 20 {
        let start = Instant::now();
        game.step().unwrap();
        if i >= 20 {
            steps.push(ms(start.elapsed()));
        }
    }
    let step = median(steps);
    let mut worst = Vec::new();
    for round in 0..9u64 {
        let tick = game.oldest_open_tick();
        assert_eq!(tick + ROLLBACK_TICKS, game.next_tick());
        game.input_at(
            tick,
            Key(round % walkers as u64),
            Thrust {
                x: round as i32 - 4,
                y: 2,
            },
        )
        .unwrap();
        let start = Instant::now();
        game.step().unwrap();
        worst.push(ms(start.elapsed()));
    }
    assert_eq!(game.rollbacks().count, 9);
    assert_eq!(game.rollbacks().ticks_rerun, 9 * ROLLBACK_TICKS);
    let worst = median(worst);
    println!(
        "  Game::step, intents on time     {step:>9.4} ms ({:+.1}% against the tick alone)",
        100. * (step - tick) / tick
    );
    println!(
        "  Game::step, intent 16 ticks late{worst:>9.4} ms = go back + 16 ticks again + the new tick ({:.1} steps); budget 16 ms",
        worst / step
    );
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![100, 100_000, 1_000_000]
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
                if n >= 100_000 {
                    case(n, n, threads);
                }
            });
        }
    }
}
