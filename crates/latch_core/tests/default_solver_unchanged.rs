//! The default solver (`order_free` off) gives exactly the states it gave
//! before spheres could have their own size, mass and links. The hashes were
//! taken on the commit before that (c427551).

mod common;

use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{RegionResolver, ResolverConfig, SleepParams, SphereParams};

/// Hash after the pile settles for 400 ticks and after the floor then drops
/// far away for 300 more.
fn hashes(grains: usize, cols: usize, sleep: SleepParams) -> (u64, u64) {
    let mut world = world_with_rows_per_page(1_024);
    spawn_jittered(&mut world, grains, cols, 300);
    let params = SphereParams { sleep, ..params(8 * DIAMETER) };
    let mut resolver = RegionResolver::new(params, ResolverConfig::default());
    for _ in 0..400 {
        run_tick(&mut world, &mut resolver);
    }
    let settled = state_hash(&world);
    let mut dropped = params;
    dropped.walls.min[1] -= 100 * DIAMETER;
    resolver.set_params(dropped);
    for _ in 0..300 {
        run_tick(&mut world, &mut resolver);
    }
    (settled, state_hash(&world))
}

#[test]
fn piles_keep_their_hashes() {
    let sleep = SleepParams::for_diameter(DIAMETER);
    let found = [
        hashes(1_440, 12, sleep),
        hashes(5_760, 12, sleep),
        hashes(1_440, 12, SleepParams::OFF),
    ];
    assert_eq!(found, EXPECTED);
}

const EXPECTED: [(u64, u64); 3] = [
    (7_827_314_891_404_888_666, 12_767_815_658_942_103_788),
    (8_481_048_726_897_189_174, 17_544_916_091_031_159_990),
    (10_288_527_906_598_623_891, 706_410_708_178_290_123),
];
