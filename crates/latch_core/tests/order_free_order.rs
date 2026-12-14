//! Both solvers give the same bits for any storage order, thread
//! count and split into archetypes in a keyed world.

mod common;

use common::keyed_pile::{jittered_grains, keyed_world};
use common::sand_scene::*;
use common::sim_tick::run_tick;
use common::tunnel_scene::{passes_through_with, speeds, Target};
use latch_core::collision::{RegionResolver, ResolverConfig, ResolverError};
use latch_core::ecs::{Component, World};
use latch_core::scheduler::Key;
use latch_core::{define_component, spawn};
use std::collections::BTreeMap;

const COLS: usize = 10;
const TICKS: usize = 400;

#[derive(Clone, Copy)]
#[repr(transparent)]
struct Paint(u32);
define_component!(Paint, 8_090, "OrderFreeTestPaint");

type States = BTreeMap<Key, (Pos, Vel)>;

fn states_by_key(world: &World) -> States {
    let mut out = BTreeMap::new();
    for &archetype in world.archetypes_with(Pos::id()) {
        let storage = world.storage(archetype).unwrap();
        let keys = storage.column(Key::id()).unwrap().pages_read_typed::<Key>().unwrap();
        let pos = storage.column(Pos::id()).unwrap().pages_read_typed::<Pos>().unwrap();
        let vel = storage.column(Vel::id()).unwrap().pages_read_typed::<Vel>().unwrap();
        for ((keys, pos), vel) in keys.pages().iter().zip(pos.pages()).zip(vel.pages()) {
            out.extend(keys.iter().zip(*pos).zip(*vel).map(|((&k, &p), &v)| (k, (p, v))));
        }
    }
    out
}

/// The grains of the pile, two of them in exactly the same place.
fn grains() -> Vec<(Key, Pos)> {
    let mut grains = jittered_grains(COLS, COLS, 8, 300);
    grains[555].1 = grains[444].1;
    grains
}

/// Settle the pile, then take its floor away: it sleeps, wakes and falls.
/// Returns the states after every 20th tick.
fn run(mut world: World, order_free: bool, threads: usize) -> Vec<States> {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut params = params((COLS as i32 + 2) * DIAMETER / 2);
        let mut resolver = RegionResolver::new(params, ResolverConfig { order_free, ..ResolverConfig::default() });
        let mut out = Vec::new();
        for tick in 0..TICKS {
            if tick == TICKS - 60 {
                params.walls.min[1] -= 40 * DIAMETER;
                resolver.set_params(params);
            }
            run_tick(&mut world, &mut resolver);
            if tick % 20 == 19 {
                out.push(states_by_key(&world));
            }
        }
        out
    })
}

#[test]
fn any_storage_order_and_thread_count_gives_the_same_bits() {
    let grains = grains();
    let expected = run(keyed_world(&grains, 1), true, 1);
    let asleep = expected[TICKS / 20 - 4].values().filter(|(_, v)| v.rest >= 30).count();
    assert!(asleep > grains.len() / 2, "only {asleep} grains fell asleep before the floor went");
    for (order, threads) in [(2, 1), (3, 4), (4, 8)] {
        assert!(run(keyed_world(&grains, order), true, threads) == expected, "order {order}, {threads} threads");
    }
    // Equal keys also give the region solver a stable visiting order.
    assert!(run(keyed_world(&grains, 1), false, 1) == run(keyed_world(&grains, 2), false, 8));
}

#[test]
fn grains_with_other_components_collide_the_same() {
    let grains = grains();
    for order_free in [false, true] {
        let mut world = World::new();
        for &(key, pos) in &grains {
            if key.0 % 3 == 0 {
                spawn!(world, key, pos, Vel::ZERO, Paint(7));
            } else {
                spawn!(world, key, pos, Vel::ZERO);
            }
        }
        assert!(run(world, order_free, 4) == run(keyed_world(&grains, 1), order_free, 4));
    }
}

#[test]
fn nothing_tunnels_at_any_speed_the_velocity_type_allows() {
    let config = ResolverConfig { order_free: true, ..ResolverConfig::default() };
    for target in [Target::Grain, Target::GrainWall, Target::BoxWall] {
        for (share, speed) in speeds() {
            assert!(!passes_through_with(target, speed, config), "{target:?}: passed through at {share} D per tick");
        }
    }
}

#[test]
fn misuse_is_an_error() {
    let mut keyless = World::new();
    spawn!(keyless, Pos { x: 0, y: 0, z: 0 }, Vel::ZERO);
    let order_free = ResolverConfig { order_free: true, ..ResolverConfig::default() };
    let missing = RegionResolver::new(params(DIAMETER), order_free).run::<Sand>(&mut keyless);
    assert!(matches!(missing, Err(ResolverError::MissingKey)), "{missing:?}");
    let copies = World::new();
    let unsupported =
        RegionResolver::new(params(DIAMETER), ResolverConfig::default()).run_with_copies::<Sand>(&mut keyless, &copies);
    assert!(matches!(unsupported, Err(ResolverError::CopiesNeedOrderFree)), "{unsupported:?}");
}
