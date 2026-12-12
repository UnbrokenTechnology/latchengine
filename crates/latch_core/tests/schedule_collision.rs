//! The collision resolver as an ordinary (world) system: the same result as
//! calling it by hand, the same on any thread count, and replayable from a
//! snapshot. It still breaks ties by storage row, so unlike the game-logic
//! systems its result depends on the order rows were created in; the last
//! test shows that, so it is not hidden.

mod common;

use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{RegionResolver, ResolverConfig};
use latch_core::ecs::{EntityBuilder, World};
use latch_core::scheduler::{Key, Schedule, Simulation, System, TickInputs};

const GRAINS: usize = 4_000;
const TICKS: usize = 30;

fn config() -> ResolverConfig {
    ResolverConfig {
        block_shift: 2,
        target_region_grains: 100,
        writeback_tile_rows: 256,
        ..ResolverConfig::default()
    }
}

/// Grains on a lattice, in a fixed shuffled order: (index, pos).
fn grains(order_seed: u64) -> (Vec<(usize, Pos)>, i32) {
    let cols = 16;
    let spacing = 1_960;
    let lattice_half = (cols as i32 * spacing) / 2;
    let list = shuffled(GRAINS, order_seed)
        .into_iter()
        .map(|i| {
            let (layer, rest) = ((i / (cols * cols)) as i32, i % (cols * cols));
            let (row, col) = ((rest / cols) as i32, (rest % cols) as i32);
            let x = -lattice_half + spacing / 2 + col * spacing;
            let z = -lattice_half + spacing / 2 + row * spacing;
            (
                i,
                Pos {
                    x,
                    y: DIAMETER / 2 + layer * spacing,
                    z,
                },
            )
        })
        .collect();
    (list, (cols as i32 + 1) * DIAMETER / 2)
}

fn collision_schedule(half_width: i32) -> Schedule {
    let mut resolver = RegionResolver::new(params(half_width), config());
    Schedule::build(vec![System::new("collision")
        .writes::<Pos>()
        .writes::<Vel>()
        .run_world(move |world, _| {
            resolver.run::<Sand>(world)?;
            Ok(())
        })])
    .unwrap()
}

fn simulation(order_seed: u64) -> Simulation {
    let (list, half_width) = grains(order_seed);
    let mut sim = Simulation::new(collision_schedule(half_width), 1);
    for (i, pos) in list {
        sim.spawn(
            Key(i as u64),
            EntityBuilder::new().with(pos).with(Vel::ZERO),
        )
        .unwrap();
    }
    sim
}

fn by_key(sim: &Simulation) -> Vec<(u64, Pos, Vel)> {
    sim.keys()
        .into_iter()
        .map(|k| (k.0, sim.get::<Pos>(k).unwrap(), sim.get::<Vel>(k).unwrap()))
        .collect()
}

fn in_pool<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(f)
}

#[test]
fn scheduled_collision_matches_calling_it_by_hand() {
    let (scheduled, by_hand) = in_pool(4, || {
        let mut sim = simulation(11);
        for _ in 0..TICKS {
            sim.tick(&TickInputs::new()).unwrap();
        }

        let (list, half_width) = grains(11);
        let mut world = World::new();
        let mut index_of_slot = Vec::new();
        for (i, pos) in list {
            latch_core::spawn!(world, pos, Vel::ZERO);
            index_of_slot.push(i as u64);
        }
        let mut resolver = RegionResolver::new(params(half_width), config());
        for _ in 0..TICKS {
            run_tick(&mut world, &mut resolver);
        }
        let mut by_hand: Vec<(u64, Pos, Vel)> = states_by_entity(&world)
            .into_iter()
            .map(|(slot, p, v)| (index_of_slot[slot as usize], p, v))
            .collect();
        by_hand.sort_by_key(|s| s.0);
        (by_key(&sim), by_hand)
    });
    assert_eq!(scheduled.len(), GRAINS);
    assert_eq!(scheduled, by_hand);
}

#[test]
fn scheduled_collision_is_thread_free_and_replays() {
    let run = |threads| {
        in_pool(threads, || {
            let mut sim = simulation(11);
            let mut hashes = Vec::new();
            let mut saved = None;
            for t in 0..TICKS {
                if t == 10 {
                    saved = Some(sim.save());
                }
                sim.tick(&TickInputs::new()).unwrap();
                hashes.push(sim.state_hash());
            }
            sim.restore(&saved.unwrap()).unwrap();
            let replay: Vec<u64> = (10..TICKS)
                .map(|_| {
                    sim.tick(&TickInputs::new()).unwrap();
                    sim.state_hash()
                })
                .collect();
            assert_eq!(replay, hashes[10..], "{threads} threads: replay differs");
            hashes
        })
    };
    let one = run(1);
    assert_eq!(run(8), one);
}

#[test]
fn collision_still_depends_on_row_order() {
    // Same grains, same keys, created in another order. The game-logic
    // systems give the same state here (schedule_determinism); the resolver
    // sorts grains in a block by (cell, storage row) and orders neighbours by
    // a hash of the row, so the result changes. Replacing the row by the
    // entity's `Key` in `GrainRecord` would fix it (and change results).
    let a = in_pool(2, || {
        let mut sim = simulation(11);
        for _ in 0..TICKS {
            sim.tick(&TickInputs::new()).unwrap();
        }
        sim.state_hash()
    });
    let b = in_pool(2, || {
        let mut sim = simulation(12);
        for _ in 0..TICKS {
            sim.tick(&TickInputs::new()).unwrap();
        }
        sim.state_hash()
    });
    assert_ne!(
        a, b,
        "collision no longer depends on row order: turn this test into an equality check"
    );
}
