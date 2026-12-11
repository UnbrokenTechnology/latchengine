//! With nothing moving (no gravity, no velocity) every path is a point, so
//! the region resolver must list exactly the pairs within diameter + margin
//! that a brute-force search finds, with seams between many regions and with
//! one region; and one solve must remove most of a random overlap.

mod common;

use common::brute_force::pairs_within;
use common::limits_scene::one_region;
use common::sand_scene::*;
use latch_core::collision::{measure_penetration, PenetrationReport, RegionResolver, ResolverConfig, SphereParams};
use latch_core::ecs::World;

/// The sand model without gravity.
fn still(half_width: i32) -> SphereParams {
    SphereParams { gravity: [0; 3], ..params(half_width) }
}

fn jittered_world() -> (World, i32, Vec<[i32; 3]>) {
    let mut world = world_with_rows_per_page(1 << 12);
    let half_width = spawn_jittered(&mut world, 6_000, 20, 300);
    let positions = states_by_entity(&world).iter().map(|s| [s.1.x, s.1.y, s.1.z]).collect();
    (world, half_width, positions)
}

fn after_one_solve(config: ResolverConfig) -> (PenetrationReport, u64, usize) {
    let (mut world, half_width, _) = jittered_world();
    let stats = RegionResolver::new(still(half_width), config).run::<Sand>(&mut world).unwrap();
    world.swap_buffers();
    (measure_penetration::<Sand>(&world, DIAMETER).unwrap(), stats.contacts, stats.regions)
}

#[test]
fn contacts_match_brute_force_and_overlap_shrinks() {
    let (world, _, positions) = jittered_world();
    let before = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    let expected = pairs_within(&positions, i64::from(DIAMETER + still(0).contact_margin));
    let small = ResolverConfig { block_shift: 2, target_region_grains: 64, ..ResolverConfig::default() };
    for (label, config) in [("default", ResolverConfig::default()), ("small regions", small), ("one region", one_region())] {
        let (after, contacts, regions) = after_one_solve(config);
        println!("{label:14} {regions:4} regions: {:5.2}% of the overlap left {after:?}", 100.0 * after.total / before.total);
        assert_eq!(contacts, expected, "{label}: contacts differ from brute force");
        assert!(after.total < 0.5 * before.total, "{label}: one solve left most of the overlap");
    }
}
