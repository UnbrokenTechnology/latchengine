//! Owner condition 1 (issue #8): no crash once an archetype spans several
//! pages.

mod common;

use common::sand_scene::*;
use common::sim_tick::collision_tick;
use latch_core::collision::{measure_penetration, RegionResolver, ResolverConfig};

#[test]
fn resolver_runs_on_an_archetype_with_many_pages() {
    // 64 rows per page, 3,000 grains: 47 pages.
    let mut world = world_with_rows_per_page(64);
    let half_width = spawn_lattice(&mut world, 3_000, 15, 1_960);
    let params = params(half_width);
    let storage_pages = {
        let arch = world.archetypes_with(Pos::component_id())[0];
        world.storage(arch).unwrap().column(Pos::component_id()).unwrap().page_count()
    };
    assert!(storage_pages > 40, "test needs many pages, got {storage_pages}");

    let before = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    let mut resolver = RegionResolver::new(params, ResolverConfig::default());
    for _ in 0..30 {
        let stats = collision_tick(&mut world, &mut resolver, &params);
        assert_eq!(stats.grains, 3_000);
    }
    let after = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    println!("penetration before {before:?}, after 30 ticks {after:?}");

    for (_, p, _) in states_by_entity(&world) {
        assert!(params.walls.contains([p.x, p.y, p.z]), "grain left the box: {p:?}");
    }
    assert!(after.max < f64::from(DIAMETER) / 2.0, "grains sank into each other: {after:?}");
}
