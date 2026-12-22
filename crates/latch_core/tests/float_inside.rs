//! EXPERIMENT (docs/float-inside.md): the default solver with floats inside
//! its sweeps gives the same bits on every machine and thread count, and
//! the same motion wherever the pile is in the world.

mod common;

use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{BoxWalls, Kernel, RegionResolver, ResolverConfig, SphereParams};

const GRAINS: usize = 3_000;
const TICKS: usize = 80;

/// State hashes after [`TICKS`] ticks, recorded on macOS arm64. Windows
/// x86-64 must compute the same. A change that is meant to change the
/// motion prints the new ones with `LATCH_PRINT_FLOAT_HASHES=1`.
const RECORDED: [(Kernel, u64); 3] = [(Kernel::Fixed, 0x6583_a560_cae3_64e7), (Kernel::F32, 0xd6b7_dd54_6d0a_56f8), (Kernel::F64, 0x15bb_8932_81f2_7841)];

/// Small regions, so the pile has many of them and many seams.
fn config(kernel: Kernel) -> ResolverConfig {
    ResolverConfig { block_shift: 2, target_region_grains: 100, writeback_tile_rows: 256, kernel, ..ResolverConfig::default() }
}

/// A jittered block of grains that start overlapping, fall, collide and
/// pile up; moved as a whole by `at`.
fn run(kernel: Kernel, threads: usize, at: [i32; 3]) -> (u64, Vec<(u32, Pos, Vel)>, usize) {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut world = world_with_rows_per_page(256);
        let half_width = spawn_jittered(&mut world, GRAINS, 12, 400);
        let near = params(half_width);
        move_all(&mut world, |p, v| (Pos { x: p.x + at[0], y: p.y + at[1], z: p.z + at[2] }, v));
        let walls = BoxWalls { min: [0, 1, 2].map(|a| near.walls.min[a] + at[a]), max: [0, 1, 2].map(|a| near.walls.max[a].saturating_add(at[a])) };
        let mut resolver = RegionResolver::new(SphereParams { walls, ..near }, config(kernel));
        let mut regions = 0;
        for _ in 0..TICKS {
            regions = run_tick(&mut world, &mut resolver).regions;
        }
        (state_hash(&world), states_by_entity(&world), regions)
    })
}

#[test]
fn every_kernel_gives_the_recorded_bits_on_any_thread_count() {
    let print = std::env::var_os("LATCH_PRINT_FLOAT_HASHES").is_some();
    for (kernel, recorded) in RECORDED {
        let (reference, _, regions) = run(kernel, 1, [0; 3]);
        assert!(regions > 20, "test needs many regions, got {regions}");
        for threads in [2, 4, 8] {
            assert_eq!(run(kernel, threads, [0; 3]).0, reference, "{kernel:?}, {threads} threads: state differs from 1 thread");
        }
        if print {
            println!("(Kernel::{kernel:?}, 0x{reference:016x}),");
        } else {
            assert_eq!(reference, recorded, "{kernel:?}: this machine computes other bits than the recording ({reference:016x})");
        }
    }
}

/// The kernels do differ from each other: the test above would prove
/// nothing if the pile came out the same whatever the arithmetic.
#[test]
fn the_three_kernels_give_three_different_piles() {
    let hashes = [Kernel::Fixed, Kernel::F32, Kernel::F64].map(|k| run(k, 4, [0; 3]).0);
    assert!(hashes[0] != hashes[1] && hashes[1] != hashes[2] && hashes[0] != hashes[2], "{hashes:x?}");
}

/// Floats hold only offsets between neighbours and from a grain's own
/// start, so a pile 19,000 km from the origin moves exactly like one at the
/// origin, to the last bit, also in `f32`. (The shift is a whole number of
/// blocks, so the regions are the same too.)
#[test]
fn a_pile_far_from_the_origin_moves_exactly_like_one_at_the_origin() {
    let block = DIAMETER * 4;
    let far = [block * 237_000, block * 1_000, -block * 236_999];
    assert!(far[0] > 1_800_000_000 && far[2] < -1_800_000_000);
    for kernel in [Kernel::Fixed, Kernel::F32, Kernel::F64] {
        let (_, near, _) = run(kernel, 4, [0; 3]);
        let (_, there, _) = run(kernel, 4, far);
        for (a, b) in near.iter().zip(&there) {
            assert_eq!((a.0, a.2), (b.0, b.2), "{kernel:?}: velocity or rest differs");
            assert_eq!([a.1.x + far[0], a.1.y + far[1], a.1.z + far[2]], [b.1.x, b.1.y, b.1.z], "{kernel:?}: grain {} is elsewhere", a.0);
        }
    }
}
