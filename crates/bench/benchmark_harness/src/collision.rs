//! One tick of the region resolver, in piles that do not change from tick to
//! tick, and in the air.

use crate::common::keyed_pile::{jittered_grains, keyed_world};
use crate::common::sand_scene::{params, Pos, Vel, DIAMETER};
use crate::common::sim_tick::run_tick;
use benchmark::benchmark;
use latch_core::collision::{RegionResolver, ResolverConfig, SleepParams, SphereParams};
use latch_core::ecs::World;

type Scene = (World, RegionResolver);

fn after_ticks(
    ticks: usize,
    mut world: World,
    params: SphereParams,
    config: ResolverConfig,
) -> Scene {
    let mut resolver = RegionResolver::new(params, config);
    for _ in 0..ticks {
        run_tick(&mut world, &mut resolver);
    }
    (world, resolver)
}

/// Grains filling a box from wall to wall, at rest, their rows in no order.
fn silo(count: usize, sleep: bool, config: ResolverConfig) -> Scene {
    let columns = (count as f64).cbrt().round() as usize;
    let grains = jittered_grains(columns, columns, count.div_ceil(columns * columns), 0);
    let mut params = params(columns as i32 * DIAMETER / 2);
    if !sleep {
        params.sleep = SleepParams::OFF;
    }
    after_ticks(60, keyed_world(&grains, 19), params, config)
}

fn awake(count: usize) -> Scene {
    silo(count, false, ResolverConfig::default())
}

fn asleep(count: usize) -> Scene {
    silo(count, true, ResolverConfig::default())
}

fn awake_order_free(count: usize) -> Scene {
    silo(
        count,
        false,
        ResolverConfig {
            order_free: true,
            ..ResolverConfig::default()
        },
    )
}

/// Grains two diameters apart, high above the floor: no contacts.
fn in_the_air(count: usize) -> Scene {
    let columns = (count as f64).cbrt().round() as i32;
    let spacing = 2 * DIAMETER;
    let half_width = columns * DIAMETER;
    let mut world = World::new();
    for i in 0..count as i32 {
        let (layer, row, column) = (i / (columns * columns), i / columns % columns, i % columns);
        let position = Pos {
            x: -half_width + DIAMETER + column * spacing,
            y: 400 * DIAMETER + layer * spacing,
            z: -half_width + DIAMETER + row * spacing,
        };
        latch_core::spawn!(world, position, Vel::ZERO);
    }
    after_ticks(
        10,
        world,
        params(half_width + DIAMETER),
        ResolverConfig::default(),
    )
}

#[benchmark(setup = awake, args = [10_000, 100_000])]
fn pile_awake((world, resolver): &mut Scene) {
    run_tick(world, resolver);
}

#[benchmark(setup = asleep, args = [100_000])]
fn pile_asleep((world, resolver): &mut Scene) {
    run_tick(world, resolver);
}

#[benchmark(setup = awake_order_free, args = [10_000])]
fn pile_awake_order_free((world, resolver): &mut Scene) {
    run_tick(world, resolver);
}

/// `fresh`, or the grains would land while they are measured.
#[benchmark(setup = in_the_air, args = [100_000], fresh)]
fn falling((world, resolver): &mut Scene) {
    run_tick(world, resolver);
}
