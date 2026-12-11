//! A world spread far wider than its grain count: blocks grow to thousands
//! of cells, so the partition sorts inside blocks by comparison and regions
//! bin their window sparsely. Contacts must still be exactly the brute-force
//! pairs, and the result must not depend on the thread count.

mod common;

use common::sand_scene::*;
use latch_core::collision::{RegionResolver, ResolverConfig};
use latch_core::ecs::World;

/// 50 clusters of 40 grains, clusters scattered over ±1e9 units.
fn spawn_clusters(world: &mut World) -> Vec<[i32; 2]> {
    let mut seed = 0xD1B5_4A32_D192_ED03u64;
    let mut next = |bound: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % bound
    };
    let mut positions = Vec::new();
    for _ in 0..50 {
        let cx = next(2_000_000_000) as i64 - 1_000_000_000;
        let cy = next(2_000_000_000) as i64 - 1_000_000_000;
        for _ in 0..40 {
            let x = (cx + next(12_000) as i64) as i32;
            let y = (cy + next(12_000) as i64) as i32;
            latch_core::spawn!(world, Pos { x, y }, Vel { x: 0, y: 0 });
            positions.push([x, y]);
        }
    }
    positions
}

fn brute_force_pairs(positions: &[[i32; 2]]) -> u64 {
    let reach = i64::from(DIAMETER) * i64::from(DIAMETER);
    let mut pairs = 0;
    for (i, a) in positions.iter().enumerate() {
        for b in &positions[i + 1..] {
            let (dx, dy) = (i64::from(a[0] - b[0]), i64::from(a[1] - b[1]));
            pairs += u64::from(dx * dx + dy * dy <= reach);
        }
    }
    pairs
}

fn run(threads: usize) -> (u64, u64, usize) {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut world = world_with_rows_per_page(256);
        let positions = spawn_clusters(&mut world);
        let mut resolver = RegionResolver::new(params(i32::MAX / 2), ResolverConfig::default());
        let stats = resolver.run::<Sand>(&mut world).unwrap();
        assert_eq!(stats.contacts, brute_force_pairs(&positions));
        world.swap_buffers();
        for _ in 0..5 {
            resolver.run::<Sand>(&mut world).unwrap();
            world.swap_buffers();
        }
        (state_hash(&world), stats.contacts, stats.regions)
    })
}

#[test]
fn sparse_world_finds_every_pair_and_is_deterministic() {
    let (hash, contacts, regions) = run(1);
    println!("{contacts} contacts in {regions} regions");
    assert!(contacts > 100, "test needs contacts, got {contacts}");
    assert_eq!(run(4).0, hash);
}
