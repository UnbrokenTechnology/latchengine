//! Owner condition 3: the same state after K ticks for 1 and N threads, from
//! run to run, and for any page size.

mod common;

use common::sand_scene::*;
use latch_core::collision::{RegionResolver, ResolverConfig};

const GRAINS: usize = 6_000;
const TICKS: usize = 25;

/// Small blocks and regions, so a few thousand grains give many regions and
/// many seams between them.
fn small_regions() -> ResolverConfig {
    ResolverConfig { block_shift: 3, target_region_grains: 100, writeback_tile_rows: 256, ..ResolverConfig::default() }
}

fn run(threads: usize, rows_per_page: usize) -> (u64, Vec<(u32, Pos, Vel)>, usize) {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut world = world_with_rows_per_page(rows_per_page);
        let half_width = spawn_lattice(&mut world, GRAINS, 80, 1_960);
        let params = params(half_width);
        let mut resolver = RegionResolver::new(params, small_regions());
        let mut regions = 0;
        for _ in 0..TICKS {
            gravity_step(&mut world, &params);
            regions = resolver.run::<Sand>(&mut world).unwrap().regions;
            world.swap_buffers();
        }
        (state_hash(&world), states_by_entity(&world), regions)
    })
}

#[test]
fn same_hash_for_any_thread_count_and_run() {
    let (reference, _, regions) = run(1, 256);
    assert!(regions > 20, "test needs many regions, got {regions}");
    for round in 0..2 {
        for threads in [1, 2, 4, 8] {
            let (hash, _, _) = run(threads, 256);
            assert_eq!(hash, reference, "round {round}, {threads} threads: state differs from 1 thread");
        }
    }
    println!("state hash after {TICKS} ticks: {reference:016x} ({regions} regions)");
}

#[test]
fn same_state_for_any_page_size() {
    let (_, one_page, _) = run(4, 1 << 16);
    let (_, many_pages, _) = run(4, 64);
    assert_eq!(one_page, many_pages);
}
