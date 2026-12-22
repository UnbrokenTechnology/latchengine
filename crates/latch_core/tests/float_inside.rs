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

/// One tick with `kernel` from the given state (grains in id order).
fn one_tick(state: &[(u32, Pos, Vel)], params: SphereParams, kernel: Kernel) -> Vec<(u32, Pos, Vel)> {
    let mut world = world_with_rows_per_page(256);
    for &(_, p, v) in state {
        latch_core::spawn!(world, p, v);
    }
    let mut resolver = RegionResolver::new(params, config(kernel));
    run_tick(&mut world, &mut resolver);
    states_by_entity(&world)
}

/// Grains whose position differs, the largest difference on an axis (units)
/// and the largest difference of a velocity component (units per tick).
fn difference(a: &[(u32, Pos, Vel)], b: &[(u32, Pos, Vel)]) -> (usize, i32, i32) {
    let (mut moved, mut far, mut fast) = (0, 0, 0);
    for (x, y) in a.iter().zip(b) {
        let d = [x.1.x - y.1.x, x.1.y - y.1.y, x.1.z - y.1.z].map(i32::abs).into_iter().max().unwrap();
        let v = [x.2.x - y.2.x, x.2.y - y.2.y, x.2.z - y.2.z].map(|c| i32::from(c).abs()).into_iter().max().unwrap();
        moved += usize::from(d > 0);
        far = far.max(d);
        fast = fast.max(v);
    }
    (moved, far, fast)
}

/// A settled pile's figures: top of the pile in diameters, worst overlap in
/// percent of a diameter, pairs that overlap, share asleep.
fn figures(world: &latch_core::ecs::World, diameter: i32, asleep: usize) -> String {
    let states = states_by_entity(world);
    let top = states.iter().map(|s| s.1.y).max().unwrap();
    let overlap = latch_core::collision::measure_penetration::<Sand>(world, diameter).unwrap();
    format!(
        "top {:.2} D, worst overlap {:.2} %, overlapping pairs {}, asleep {:.1} %",
        f64::from(top) / f64::from(diameter),
        100.0 * overlap.max / f64::from(diameter),
        overlap.overlapping_pairs,
        100.0 * asleep as f64 / states.len() as f64
    )
}

/// `cargo test --release -p latch_core --test float_inside -- --ignored --nocapture`
/// prints what the report quotes: how far one tick of a float kernel is
/// from the same tick in whole numbers, and what the piles look like later.
#[test]
#[ignore = "measurement"]
fn measure_the_kernels_against_each_other() {
    // 1. The same tick from the same state, along the whole-number run.
    let mut world = world_with_rows_per_page(256);
    let half_width = spawn_jittered(&mut world, GRAINS, 12, 400);
    let params = params(half_width);
    let mut resolver = RegionResolver::new(params, config(Kernel::Fixed));
    for tick in 0..=160 {
        if tick % 20 == 0 {
            let state = states_by_entity(&world);
            let fixed = one_tick(&state, params, Kernel::Fixed);
            for kernel in [Kernel::F32, Kernel::F64] {
                let (moved, far, fast) = difference(&fixed, &one_tick(&state, params, kernel));
                println!("ONE_TICK,tick {tick},{kernel:?},grains elsewhere {moved} of {GRAINS},worst {far} units,worst speed {fast} units/tick");
            }
            let (moved, far, fast) = difference(&one_tick(&state, params, Kernel::F32), &one_tick(&state, params, Kernel::F64));
            println!("ONE_TICK,tick {tick},F32 against F64,grains elsewhere {moved} of {GRAINS},worst {far} units,worst speed {fast} units/tick");
        }
        run_tick(&mut world, &mut resolver);
    }
    // 2. Piles and stacks after a long run, per kernel.
    for kernel in [Kernel::Fixed, Kernel::F32, Kernel::F64] {
        // The jittered block, poured and left to settle.
        let mut world = world_with_rows_per_page(256);
        let half_width = spawn_jittered(&mut world, GRAINS, 12, 400);
        let mut resolver = RegionResolver::new(common::sand_scene::params(half_width), config(kernel));
        let (mut asleep, mut all_asleep_at) = (0, None);
        for tick in 0..600 {
            asleep = run_tick(&mut world, &mut resolver).asleep;
            if asleep == GRAINS && all_asleep_at.is_none() {
                all_asleep_at = Some(tick);
            }
        }
        println!("PILE,{kernel:?},{}, all asleep at tick {all_asleep_at:?}", figures(&world, DIAMETER, asleep));

        // Stacking: one column of 200 grains, exactly touching, sleeping off, at 4 times gravity.
        let mut world = world_with_rows_per_page(256);
        for layer in 0..200 {
            latch_core::spawn!(world, Pos { x: 0, y: DIAMETER / 2 + layer * DIAMETER, z: 0 }, Vel::ZERO);
        }
        let column = SphereParams { gravity: [0, 4 * GRAVITY, 0], sleep: latch_core::collision::SleepParams::OFF, ..common::sand_scene::params(DIAMETER) };
        let mut resolver = RegionResolver::new(column, ResolverConfig { kernel, ..ResolverConfig::default() });
        let mut closest = i32::MAX;
        for _ in 0..600 {
            run_tick(&mut world, &mut resolver);
            let mut ys: Vec<i32> = states_by_entity(&world).iter().map(|s| s.1.y).collect();
            ys.sort_unstable();
            closest = closest.min(ys.windows(2).map(|w| w[1] - w[0]).min().unwrap());
        }
        let states = states_by_entity(&world);
        let sideways = states.iter().map(|s| s.1.x.abs().max(s.1.z.abs())).max().unwrap();
        let moving = states.iter().map(|s| i32::from(s.2.x).abs().max(i32::from(s.2.y).abs()).max(i32::from(s.2.z).abs())).max().unwrap();
        println!("COLUMN,{kernel:?},{}, closest spacing ever {closest} (touching = {DIAMETER}), sideways drift {sideways} units, fastest grain at the end {moving} units/tick", figures(&world, DIAMETER, 0));

        // Stacking: a pyramid of grains in a 2D triangle, 20 wide at the base, resting in the dips.
        let mut world = world_with_rows_per_page(256);
        let rise = 1_733; // sqrt(3) / 2 diameters, rounded up
        for row in 0..20 {
            for k in 0..20 - row {
                latch_core::spawn!(world, Pos { x: row * DIAMETER / 2 + k * DIAMETER, y: DIAMETER / 2 + row * rise, z: 0 }, Vel::ZERO);
            }
        }
        let wide = SphereParams { sleep: latch_core::collision::SleepParams::OFF, ..common::sand_scene::params(40 * DIAMETER) };
        let mut resolver = RegionResolver::new(wide, ResolverConfig { kernel, ..ResolverConfig::default() });
        for _ in 0..600 {
            run_tick(&mut world, &mut resolver);
        }
        let states = states_by_entity(&world);
        let moving = states.iter().map(|s| i32::from(s.2.x).abs().max(i32::from(s.2.y).abs()).max(i32::from(s.2.z).abs())).max().unwrap();
        println!("PYRAMID,{kernel:?},{}, fastest grain at the end {moving} units/tick", figures(&world, DIAMETER, 0));
    }
}

/// How long jittered piles take to fall asleep with each kernel, and what
/// is still awake when they do not: prints `SLEEP` lines for the report.
#[test]
#[ignore = "measurement"]
fn measure_how_piles_fall_asleep() {
    const LIMIT: usize = 6_000;
    for (cols, layers, jitter) in [(8, 20, 300), (8, 20, 100), (6, 30, 300), (12, 12, 400), (16, 8, 200), (10, 30, 300)] {
        let grains = cols * cols * layers;
        for kernel in [Kernel::Fixed, Kernel::F32, Kernel::F64] {
            let mut world = world_with_rows_per_page(1 << 9);
            let half_width = spawn_jittered(&mut world, grains, cols, jitter);
            let params = common::limits_scene::params_for(DIAMETER, half_width);
            let mut resolver = RegionResolver::new(params, ResolverConfig { kernel, ..ResolverConfig::default() });
            let (mut asleep_at, mut awake_at_2000, mut awake_at_end) = (None, 0, 0);
            for tick in 0..LIMIT {
                let asleep = run_tick(&mut world, &mut resolver).asleep;
                if tick + 1 == 2_000 {
                    awake_at_2000 = grains - asleep;
                }
                awake_at_end = grains - asleep;
                if asleep == grains {
                    asleep_at = Some(tick);
                    break;
                }
            }
            let fastest = states_by_entity(&world).iter().map(|s| i32::from(s.2.x).abs().max(i32::from(s.2.y).abs()).max(i32::from(s.2.z).abs())).max().unwrap();
            println!("SLEEP,{cols}x{cols}x{layers} jitter {jitter},{kernel:?},all asleep at {asleep_at:?},awake at 2000: {awake_at_2000},awake at the end: {awake_at_end},fastest grain {fastest} units/tick,{}", figures(&world, DIAMETER, grains - awake_at_end));
        }
    }
}
