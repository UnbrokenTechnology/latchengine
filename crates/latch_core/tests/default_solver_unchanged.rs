//! The default solver (`order_free` off) gives exactly the states it gave
//! when it began to count in whole numbers. Until then the hashes were those
//! of c427551, before spheres could have their own size, mass and links.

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
    (2_286_266_164_331_082_621, 9_083_036_905_320_157_390),
    (1_516_335_175_304_591_181, 16_420_277_894_209_662_149),
    (7_908_979_226_025_258_687, 14_058_843_893_289_280_128),
];
