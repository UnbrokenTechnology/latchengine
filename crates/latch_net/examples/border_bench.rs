//! What the exchange between two servers costs per tick.
//!
//! `cargo run --release -p latch_net --example border_bench [bodies...]`
//! (default 100000 and 1000000: all bodies of the world, half of them on
//! each server). Bodies of 52 bytes, 36 written every tick, evenly spread
//! over two cells of 192 m. They walk at up to 5 m/s along x, so some change
//! server every tick. The margin is chosen so that 1%, 5% or 20% of all
//! bodies are near enough to the border to be copied.
//!
//! - "one server": `Game::step` of the whole world, all threads;
//! - "step": a server's own `Game::step`, waiting for the other left out;
//! - "exchange": the part of it that finds, copies, sends and takes in;
//! - "late 16": a step after an input 16 ticks late: both run 17 ticks.
//!
//! Medians over the ticks of server 0; the servers run at the same time,
//! each on half of the threads.

use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Schedule, Simulation, System};
use latch_core::{define_component, game::movement, Game, Key, Position, Velocity};
use latch_net::authority::AuthorityMap;
use latch_net::cell::CELL_METRES;
use latch_net::exchange::BorderExchange;
use latch_net::in_process::{peers, PeerSide};
use latch_net::territory::Territory;
use latch_net::NodeId;
use std::time::Instant;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Health {
    hp: i32,
    max: i32,
}
define_component!(Health { hp, max }, "border_bench.Health");
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Cooldown {
    left: i32,
}
define_component!(Cooldown { left }, "border_bench.Cooldown");
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Thrust {
    x: i32,
    z: i32,
}
define_component!(Thrust { x, z }, "border_bench.Thrust");
latch_core::define_random_stream!(Regen, 1);

const CELL: i32 = CELL_METRES * 100_000;

fn schedule() -> Schedule {
    let steer = System::new("steer")
        .reads::<Position>()
        .reads::<Thrust>()
        .writes::<Velocity>()
        .each(|c| {
            let (p, t) = (c.read::<Position>()?, c.read::<Thrust>()?);
            let v = c.write::<Velocity>()?;
            for i in 0..c.len() {
                v[i].z = (v[i].z + t[i].z).clamp(-8_000, 8_000);
                if (p[i].x >= CELL && v[i].x > 0) || (p[i].x <= -CELL && v[i].x < 0) {
                    v[i].x = -v[i].x;
                }
            }
            Ok(())
        });
    let regen = System::new("regen")
        .writes::<Health>()
        .rolls::<Regen>()
        .each(|c| {
            let (keys, h) = (c.keys()?, c.write::<Health>()?);
            let rolls = c.rolls::<Regen>()?;
            for i in 0..c.len() {
                let r = rolls.of(keys[i]).next_u64();
                h[i].hp = (h[i].hp + (r % 5) as i32 - 2).clamp(0, h[i].max);
            }
            Ok(())
        });
    let cooldown = System::new("cooldown").writes::<Cooldown>().each(|c| {
        for x in c.write::<Cooldown>()?.iter_mut() {
            x.left = if x.left <= 0 { 30 } else { x.left - 1 };
        }
        Ok(())
    });
    Schedule::build(vec![steer, regen, cooldown, movement()]).expect("bench schedule")
}

/// The bodies of one side of the border, or of both.
fn game(bodies: u64, side: Option<bool>) -> Game {
    let mut sim = Simulation::new(schedule(), 7);
    for i in 0..bodies {
        let s = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let x = (s % (2 * CELL as u64)) as i32 - CELL;
        if side.is_some_and(|east| east != (x >= 0)) {
            continue;
        }
        let velocity = Velocity::new(
            (s >> 40) as i32 % 8_001 * if i % 2 == 0 { 1 } else { -1 },
            0,
            0,
        );
        let body = EntityBuilder::new()
            .with(Position {
                x,
                y: 0,
                z: ((s >> 20) % CELL as u64) as i32,
            })
            .with(velocity)
            .with(Thrust {
                x: 0,
                z: (i % 3) as i32 - 1,
            })
            .with(Health { hp: 50, max: 100 })
            .with(Cooldown {
                left: (i % 30) as i32,
            });
        sim.spawn(Key(i), body).unwrap();
    }
    Game::from_simulation(sim)
}

const WARM_UP: u64 = 20;
const TICKS: u64 = 80;
const LATE_ROUNDS: u64 = 5;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[derive(Default)]
struct Cost {
    step: Vec<f64>,
    sending: Vec<f64>,
    receiving: Vec<f64>,
    late: Vec<f64>,
    copies: u64,
    handed: u64,
    bytes: u64,
    hash: u64,
}

/// Steps on time, then steps after an input that is 16 ticks late.
fn measure(mut game: Game, exchange: Option<(u64, u32, PeerSide)>) -> Cost {
    let mut cost = Cost::default();
    let mut meter = None;
    if let Some((me, margin, link)) = exchange {
        let map = AuthorityMap::two_cells(NodeId(0), NodeId(1));
        let links = [(NodeId(1 - me), link)];
        let exchange = BorderExchange::new(NodeId(me), Territory::new(map, margin), links);
        meter = Some(exchange.traffic());
        game.join(exchange);
    }
    let read = || meter.as_ref().map(|m| m.read()).unwrap_or_default();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    for tick in 0..WARM_UP + TICKS {
        let (before, start) = (read(), Instant::now());
        game.step().unwrap();
        let (after, spent) = (read(), start.elapsed());
        if tick >= WARM_UP {
            cost.step.push(ms(spent - (after.waiting - before.waiting)));
            cost.sending.push(ms(after.sending - before.sending));
            cost.receiving.push(ms(after.receiving - before.receiving));
            cost.copies += after.copies_held - before.copies_held;
            cost.handed += after.handed_out - before.handed_out;
            cost.bytes += after.bytes_out - before.bytes_out;
        }
    }
    for _ in 0..LATE_ROUNDS {
        // The same input on every server: only one of them has the body.
        let late = game.next_tick() - 16;
        game.input_at(late, Key(5), Cooldown { left: 9 }).unwrap();
        let (before, start) = (read(), Instant::now());
        game.step().unwrap();
        cost.late
            .push(ms(start.elapsed() - (read().waiting - before.waiting)));
    }
    cost.hash = game.simulation().state_hash();
    cost
}

fn on_threads<T: Send>(threads: usize, run: impl FnOnce() -> T + Send) -> T {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
    pool.unwrap().install(run)
}

fn main() {
    let sizes: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![100_000, 1_000_000]
    } else {
        sizes
    };
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(2, 16);
    println!("{threads} threads; two servers have {} each", threads / 2);
    for bodies in sizes {
        let one = on_threads(threads, || measure(game(bodies, None), None));
        println!(
            "\n{bodies} bodies, one server: step {:.2} ms, late 16 {:.1} ms",
            median(one.step),
            median(one.late)
        );
        println!("| Near the border | Step | Exchange: send | take in | share of step | Late 16 | Copies held | Handed over per tick | Sent per tick |");
        println!("|---|---|---|---|---|---|---|---|---|");
        for percent in [1, 5, 20] {
            // Copied: everything within the margin on both sides.
            let margin = (i64::from(CELL) * percent / 100) as u32;
            let (a, b) = peers();
            let run = |me: u64, link| {
                on_threads(threads / 2, || {
                    measure(game(bodies, Some(me == 1)), Some((me, margin, link)))
                })
            };
            let (a, b) = std::thread::scope(|scope| {
                let (a, b) = (scope.spawn(|| run(0, a)), scope.spawn(|| run(1, b)));
                (a.join().unwrap(), b.join().unwrap())
            });
            assert_eq!(a.hash.wrapping_add(b.hash), one.hash, "the same world");
            let (step, send, take) = (median(a.step), median(a.sending), median(a.receiving));
            println!(
                "| {percent}% | {step:.2} ms | {send:.2} ms | {take:.2} ms | {:.0}% | {:.1} ms | {} | {:.1} | {:.2} MB |",
                100. * (send + take) / step,
                median(a.late),
                a.copies / TICKS,
                a.handed as f64 / TICKS as f64,
                a.bytes as f64 / TICKS as f64 / f64::from(1 << 20)
            );
        }
    }
}
