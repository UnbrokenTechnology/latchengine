//! Cost of the query views per tick (issues #33 and #17).
//!
//! `cargo run --release -p latch_core --example query_bench [bodies...]`
//! (default 100000 1000000). Bodies lie at random in a layer 4 m high with
//! one body per cubic meter, of radius 0.1 to 0.5 m ("alike") or with one in
//! a thousand of 5 to 20 m ("mixed"). They move every tick. "Build" is a
//! view's whole rebuild. "Ask" is one question per body, for all bodies, on
//! all threads. Prints average, median and slowest of 60 ticks after 10 to
//! warm up. The loop over everything is measured at 10000 bodies.

use latch_core::collision::SphereBody;
use latch_core::define_component;
use latch_core::ecs::query::*;
use latch_core::ecs::{Component, EntityBuilder, World};
use latch_core::{Key, Position};
use rayon::prelude::*;
use std::hint::black_box;
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
#[repr(transparent)]
struct Faction(u32);
define_component!(Faction { 0 }, "query_bench.Faction");

impl Attribute for Faction {
    fn attribute(&self) -> u64 {
        u64::from(self.0)
    }
}

const TICKS: usize = 60;
const WARM_UP: usize = 10;
const METER: i32 = 100_000;
const LOOP_BODIES: usize = 10_000;

fn random(state: &mut u64, lo: i32, hi: i32) -> i32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    lo + ((*state >> 33) % (hi - lo + 1) as u64) as i32
}

fn scene(n: usize, mixed: bool) -> World {
    let side = (((n / 4) as u64).isqrt() as i32 * METER).max(METER);
    let mut state = 7;
    let mut world = World::new();
    for i in 0..n {
        let mut r = |lo, hi| random(&mut state, lo, hi);
        let at = Position {
            x: r(0, side),
            y: r(0, 4 * METER),
            z: r(0, side),
        };
        let big = mixed && i % 1000 == 0;
        let radius = if big {
            r(5 * METER, 20 * METER)
        } else {
            r(METER / 10, METER / 2)
        };
        let body = SphereBody {
            diameter: 2 * radius,
            mass: 1,
        };
        let faction = Faction(r(0, 15) as u32);
        // Keys as spawned in play: spread over all 64 bits.
        let key = Key::derive(Key(1), 0, i as u64);
        world
            .spawn(
                EntityBuilder::new()
                    .with(at)
                    .with(body)
                    .with(faction)
                    .with(key),
            )
            .unwrap();
    }
    world
}

/// Move everybody a little: 0 to 6 cm, back and forth.
fn step(world: &mut World, tick: usize) {
    let sign = if (tick / 8).is_multiple_of(2) { 1 } else { -1 };
    world.for_each(&[Position::id()], |storage| {
        let column = storage.column_mut(Position::id()).unwrap();
        for page in 0..column.page_count() {
            let rows = column.page_range(page);
            let old = column
                .slice_read_typed::<Position>(rows.clone())
                .unwrap()
                .to_vec();
            let new = column.slice_write_typed::<Position>(rows).unwrap();
            for (new, p) in new.iter_mut().zip(old) {
                *new = Position {
                    x: p.x + sign * (p.z & 4095),
                    y: p.y,
                    z: p.z - sign * (p.x & 4095),
                };
            }
        }
        column.swap_buffers();
    });
}

/// Milliseconds per tick of each part, by name, in the order first seen.
#[derive(Default)]
struct Report(Vec<(&'static str, Vec<f64>)>);

impl Report {
    fn time<R>(&mut self, name: &'static str, f: impl FnOnce() -> R) -> R {
        let start = Instant::now();
        let result = black_box(f());
        let ms = start.elapsed().as_secs_f64() * 1e3;
        match self.0.iter_mut().find(|(n, _)| *n == name) {
            Some((_, times)) => times.push(ms),
            None => self.0.push((name, vec![ms])),
        }
        result
    }

    fn print(self, bodies: usize) {
        for (name, mut times) in self.0 {
            times.drain(..WARM_UP.min(times.len() - 1));
            let average = times.iter().sum::<f64>() / times.len() as f64;
            times.sort_by(f64::total_cmp);
            let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
            println!("| {bodies} | {name} | {average:.2} | {median:.2} | {worst:.2} |");
        }
    }
}

struct Body {
    key: Key,
    faction: u32,
    at: Position,
    radius: i64,
}

fn bodies(world: &World) -> Vec<Body> {
    let mut all = Vec::new();
    for (_, storage) in world.archetypes() {
        let at = storage
            .column(Position::id())
            .unwrap()
            .pages_read_typed::<Position>()
            .unwrap();
        let sizes = storage
            .column(SphereBody::id())
            .unwrap()
            .pages_read_typed::<SphereBody>()
            .unwrap();
        let keys = storage
            .column(Key::id())
            .unwrap()
            .pages_read_typed::<Key>()
            .unwrap();
        let factions = storage
            .column(Faction::id())
            .unwrap()
            .pages_read_typed::<Faction>()
            .unwrap();
        for i in 0..storage.entity_count() {
            let radius = i64::from(sizes.get(i).unwrap().diameter / 2);
            all.push(Body {
                key: *keys.get(i).unwrap(),
                faction: factions.get(i).unwrap().0,
                at: *at.get(i).unwrap(),
                radius,
            });
        }
    }
    all
}

// A direction is up to 1.42 times as long as its longer side.
latch_core::define_world_limits!(Open { look: 80 METERS, widest_body: 40 METERS });
latch_core::define_range!(Look, 80 METERS in Open);

/// 50 m, in one of 64 flat or slightly tilted directions.
fn ray(from: Position, i: usize) -> Ray {
    let around = (i * 37 % 64) as i32 - 32;
    let (dx, dz) = if i.is_multiple_of(2) {
        (32, around)
    } else {
        (around, -32)
    };
    let far = 50 * METER / 32;
    let to = Position {
        x: from.x + dx * far,
        y: from.y + (i % 5) as i32 * METER / 4,
        z: from.z + dz * far,
    };
    Ray::within::<Look>(from, to)
}

fn per_body(all: &[Body], ask: impl Fn(usize, &Body) -> u64 + Sync) -> u64 {
    all.par_iter()
        .with_min_len(256)
        .enumerate()
        .map(|(i, b)| ask(i, b))
        .sum()
}

fn run(n: usize, mixed: bool) {
    let mut world = scene(n, mixed);
    let mut report = Report::default();
    let (mut grid, mut bvh, mut index) = (
        SpatialGrid::new(METER as u32),
        Bvh::default(),
        InvertedIndex::default(),
    );
    let (mut near, mut touching, mut hits) = (0, 0, 0);
    for tick in 0..WARM_UP + TICKS {
        step(&mut world, tick);
        let source = ViewSource::of(&world);
        report.time("grid: build", || {
            QueryView::<Position>::build(&mut grid, &source).unwrap()
        });
        report.time("BVH: build", || {
            QueryView::<Position>::build(&mut bvh, &source).unwrap()
        });
        report.time("index: build", || {
            QueryView::<Faction>::build(&mut index, &source).unwrap()
        });
        let all = bodies(&world);
        near = report.time("grid: centers within 1 m", || {
            per_body(&all, |_, b| {
                let mut count = 0;
                grid.for_each_near(b.at, latch_core::distance!(Look, 1 METERS), |_| count += 1);
                count
            })
        });
        touching = report.time("BVH: surfaces within 0.5 m", || {
            per_body(&all, |_, b| {
                let mut count = 0;
                bvh.for_each_near(b.at, latch_core::distance!(Look, 0.5 METERS), |_| {
                    count += 1
                });
                count
            })
        });
        hits = report.time("BVH: first hit of a 50 m ray", || {
            per_body(&all, |i, b| {
                // Not the one that looks.
                u64::from(
                    bvh.first_hit_where(&ray(b.at, i), |key| key != b.key)
                        .is_some(),
                )
            })
        });
        report.time("index: keys of a faction", || {
            per_body(&all, |i, _| index.get(i as u64 % 16).len() as u64)
        });
        if n <= LOOP_BODIES {
            let looped = report.time("loop: centers within 1 m", || {
                per_body(&all, |_, a| {
                    all.iter()
                        .map(|b| u64::from(within(a, b, i64::from(METER))))
                        .sum()
                })
            });
            assert_eq!(looped, near);
            let reach = i64::from(METER / 2);
            let looped = report.time("loop: surfaces within 0.5 m", || {
                per_body(&all, |_, a| {
                    all.iter()
                        .map(|b| u64::from(within(a, b, reach + b.radius)))
                        .sum()
                })
            });
            assert_eq!(looped, touching);
            report.time("loop: keys of a faction", || {
                per_body(&all, |i, _| {
                    all.iter().filter(|b| b.faction == i as u32 % 16).count() as u64
                })
            });
        }
    }
    report.print(n);
    let each = |sum: u64| sum as f64 / n as f64;
    println!(
        "\nFound per question: {:.1} centers, {:.1} surfaces, {:.2} ray hits.\n",
        each(near),
        each(touching),
        each(hits)
    );
}

fn within(a: &Body, b: &Body, reach: i64) -> bool {
    let away = [a.at.x - b.at.x, a.at.y - b.at.y, a.at.z - b.at.z].map(i64::from);
    away.iter().map(|d| d * d).sum::<i64>() <= reach * reach
}

fn main() {
    let mut sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    if sizes.is_empty() {
        sizes = vec![100_000, 1_000_000];
    }
    sizes.insert(0, LOOP_BODIES);
    println!(
        "{} threads, {}-{}",
        rayon::current_num_threads(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for mixed in [false, true] {
        println!(
            "\n## {}\n",
            if mixed { "Mixed sizes" } else { "Alike sizes" }
        );
        for &n in &sizes {
            println!(
                "| Bodies | Part | Average ms | Median ms | Slowest ms |\n|---|---|---|---|---|"
            );
            run(n, mixed);
        }
    }
}
