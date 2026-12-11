//! Owner condition 2: ns per contact per tick, old in-place resolver against
//! the region resolver, on 1 thread and on all threads.
//!
//! `cargo run --release -p latch_core --example region_resolver_bench [grains...]`
//! (default 100000 1000000). Scene: a jammed square lattice (spacing 1960,
//! diameter 2000, about 2 contacts per grain) under gravity, rows in shuffled
//! order (as after grains have mixed). Each tick runs the gravity step, then
//! the resolver with 10 iterations; only the resolver is timed. The old
//! resolver needs the archetype in one page, so it gets a world with one
//! huge page; the region resolver uses the detected page size.

#[path = "../tests/common/mod.rs"]
mod common;

use common::in_place_reference::in_place_resolve;
use common::sand_scene::*;
use latch_core::collision::{RegionResolver, ResolverConfig};
use latch_core::ecs::{Component, World};
use std::time::{Duration, Instant};

const ITERATIONS: usize = 10;

fn main() {
    let grains: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let grains = if grains.is_empty() { vec![100_000, 1_000_000] } else { grains };
    let all_threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!("iterations {ITERATIONS}, threads available {all_threads}");
    println!("{:>9} {:<26} {:>6} {:>10} {:>10} {:>12}", "grains", "resolver", "pages", "contacts", "ms/tick", "ns/contact");
    for &n in &grains {
        bench_old(n);
        for threads in [1, all_threads] {
            bench_regions(n, threads, ITERATIONS, "regions");
            bench_regions(n, threads, 0, "regions, 0 it (overhead)");
        }
    }
}

fn scene(n: usize, world: &mut World) -> i32 {
    let cols = (n as f64).sqrt().round() as usize;
    spawn_lattice(world, n, cols, 1_960)
}

fn pages(world: &World) -> usize {
    let arch = world.archetypes_with(Pos::id())[0];
    world.storage(arch).unwrap().column(Pos::id()).unwrap().page_count()
}

fn report(n: usize, label: &str, pages: usize, contacts: u64, per_tick: Duration) {
    let ms = per_tick.as_secs_f64() * 1e3;
    let ns = per_tick.as_secs_f64() * 1e9 / contacts.max(1) as f64;
    println!("{n:>9} {label:<26} {pages:>6} {contacts:>10} {ms:>10.2} {ns:>12.1}");
}

fn bench_old(n: usize) {
    let mut world = world_with_rows_per_page((n + 1).next_power_of_two());
    let params = params(scene(n, &mut world));
    let ticks = if n > 300_000 { 2 } else { 4 };
    let (mut rebuild, mut solve, mut contacts) = (Duration::ZERO, Duration::ZERO, 0);
    for _ in 0..ticks {
        gravity_step(&mut world, &params);
        let pass = in_place_resolve(&mut world, &params, ITERATIONS).expect("one page");
        world.swap_buffers();
        (rebuild, solve, contacts) = (rebuild + pass.rebuild, solve + pass.solve, contacts + pass.contacts);
    }
    let contacts = contacts / ticks as u64;
    report(n, "old in-place, 1 thread", pages(&world), contacts, (rebuild + solve) / ticks);
    report(n, "  of which relation build", pages(&world), contacts, rebuild / ticks);
}

fn bench_regions(n: usize, threads: usize, iterations: usize, label: &str) {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut world = World::new();
        let params = params(scene(n, &mut world));
        let config = ResolverConfig { iterations, ..ResolverConfig::default() };
        let mut resolver = RegionResolver::new(params, config);
        let ticks = 6;
        let (mut elapsed, mut contacts) = (Duration::ZERO, 0);
        for tick in 0..=ticks {
            gravity_step(&mut world, &params);
            let started = Instant::now();
            let stats = resolver.run::<Sand>(&mut world).unwrap();
            if tick > 0 {
                elapsed += started.elapsed();
                contacts += stats.contacts;
            }
            world.swap_buffers();
        }
        let label = format!("{label}, {threads} thr");
        report(n, &label, pages(&world), contacts / ticks as u64, elapsed / ticks as u32);
    });
}
