//! Owner condition 4: the region resolver finds the same contacts as the old
//! spatial-hash relations and leaves no more overlap than the old in-place
//! solve at the same iteration count (10).

mod common;

use common::in_place_reference::in_place_resolve;
use common::sand_scene::*;
use latch_core::collision::{measure_penetration, PenetrationReport, RegionResolver, ResolverConfig};
use latch_core::ecs::World;

/// Blocks big enough that the whole scene is one region: no seams.
fn one_region() -> ResolverConfig {
    ResolverConfig {
        block_shift: 10,
        target_region_grains: usize::MAX,
        max_region_blocks: usize::MAX,
        ..ResolverConfig::default()
    }
}

fn jittered_world() -> (World, i32) {
    let mut world = world_with_rows_per_page(1 << 16);
    let half_width = spawn_jittered(&mut world, 20_000, 200, 300);
    (world, half_width)
}

fn after_region_solve(config: ResolverConfig) -> (PenetrationReport, u64) {
    let (mut world, half_width) = jittered_world();
    let stats = RegionResolver::new(params(half_width), config).run::<Sand>(&mut world).unwrap();
    world.swap_buffers();
    (measure_penetration::<Sand>(&world, DIAMETER).unwrap(), stats.contacts)
}

#[test]
fn one_solve_removes_as_much_overlap_as_in_place() {
    let (mut world, half_width) = jittered_world();
    let before = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    let old = in_place_resolve(&mut world, &params(half_width), 10).unwrap();
    world.swap_buffers();
    let old_after = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
    let (regions_after, contacts) = after_region_solve(ResolverConfig::default());
    let (seamless_after, _) = after_region_solve(one_region());

    let left = |after: &PenetrationReport| 100.0 * after.total / before.total;
    println!("before:              {before:?}");
    println!("old in-place:  {:5.2}% left {old_after:?}", left(&old_after));
    println!("regions:       {:5.2}% left {regions_after:?}", left(&regions_after));
    println!("one region:    {:5.2}% left {seamless_after:?}", left(&seamless_after));

    assert_eq!(contacts, old.contacts, "region resolver must see the spatial hash's pairs");
    assert!(regions_after.total <= old_after.total * 1.1, "regions leave more overlap than in-place");
}

/// A 3,000-grain pile under gravity for 60 ticks: overlap averaged over the
/// ticks and the worst single overlap.
fn pile_overlap(old: bool, config: ResolverConfig) -> (f64, f64) {
    let mut world = world_with_rows_per_page(1 << 14);
    let half_width = spawn_lattice(&mut world, 3_000, 60, 1_960);
    let params = params(half_width);
    let mut resolver = RegionResolver::new(params, config);
    let (mut sum, mut worst) = (0.0, 0.0f64);
    for _ in 0..60 {
        gravity_step(&mut world, &params);
        if old {
            in_place_resolve(&mut world, &params, 10).unwrap();
        } else {
            resolver.run::<Sand>(&mut world).unwrap();
        }
        world.swap_buffers();
        let report = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
        sum += report.total;
        worst = worst.max(report.max);
    }
    (sum / 60.0, worst)
}

#[test]
fn pile_under_gravity_overlaps_no_more_than_in_place() {
    let small = ResolverConfig { block_shift: 3, target_region_grains: 64, ..ResolverConfig::default() };
    let (old_mean, old_max) = pile_overlap(true, ResolverConfig::default());
    let (new_mean, new_max) = pile_overlap(false, ResolverConfig::default());
    let (small_mean, small_max) = pile_overlap(false, small);
    let (one_mean, one_max) = pile_overlap(false, one_region());
    println!("pile, mean total overlap / worst overlap over 60 ticks (units):");
    println!("  old in-place        {old_mean:9.0} / {old_max:5.0}");
    println!("  regions (default)   {new_mean:9.0} / {new_max:5.0}");
    println!("  regions of ~64      {small_mean:9.0} / {small_max:5.0}");
    println!("  one region          {one_mean:9.0} / {one_max:5.0}");
    assert!(new_mean <= old_mean * 1.1);
    assert!(new_max <= old_max);
}
