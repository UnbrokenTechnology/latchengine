//! Owner condition 1 (issue #8): no crash once an archetype spans several
//! pages. The old resolver took a whole-archetype slice and failed with
//! `RangeCrossesPage` at one page + 1 grain.

mod common;

use common::in_place_reference::in_place_resolve;
use common::sand_scene::*;
use latch_core::collision::{measure_penetration, RegionResolver, ResolverConfig};

#[test]
fn resolver_runs_on_an_archetype_with_many_pages() {
    // 64 rows per page, 3,000 grains: 47 pages.
    let mut world = world_with_rows_per_page(64);
    let half_width = spawn_lattice(&mut world, 3_000, 60, 1_960);
    let params = params(half_width);
    let storage_pages = {
        let arch = world.archetypes_with(Pos::component_id())[0];
        world.storage(arch).unwrap().column(Pos::component_id()).unwrap().page_count()
    };
    assert!(storage_pages > 40, "test needs many pages, got {storage_pages}");

    let before = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    let mut resolver = RegionResolver::new(params, ResolverConfig::default());
    for _ in 0..30 {
        gravity_step(&mut world, &params);
        let stats = resolver.run::<Sand>(&mut world).expect("resolver must not fail on many pages");
        world.swap_buffers();
        assert_eq!(stats.grains, 3_000);
    }
    let after = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    println!("penetration before {before:?}, after 30 ticks {after:?}");

    for (_, p, _) in states_by_entity(&world) {
        assert!(p.x >= params.min_x && p.x <= params.max_x && p.y >= params.floor_y, "grain left the box: {p:?}");
    }
    assert!(after.max < f64::from(DIAMETER) / 2.0, "grains sank into each other: {after:?}");
}

#[test]
fn old_in_place_resolver_cannot_run_past_one_page() {
    let mut world = world_with_rows_per_page(64);
    let half_width = spawn_lattice(&mut world, 65, 13, 1_960);
    assert!(in_place_resolve(&mut world, &params(half_width), 1).is_none());
}
