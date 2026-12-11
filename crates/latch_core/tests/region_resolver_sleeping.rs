//! Step 3: grains at rest fall asleep, stay solid, and wake when their
//! support goes or something hits them.

mod common;

use common::limits_scene::one_region;
use common::sand_scene::{state_hash, states_by_entity, Pos, Vel, DIAMETER};
use common::sim_tick::run_tick;
use common::sleep_scene::{remove_floor, settled_pile};
use latch_core::collision::ResolverConfig;

const COLS: usize = 8;
const LAYERS: usize = 30;
const SETTLE: usize = 600;

fn small_regions() -> ResolverConfig {
    ResolverConfig { block_shift: 2, target_region_grains: 100, ..ResolverConfig::default() }
}

#[test]
fn a_settled_pile_falls_asleep() {
    for (name, config) in [("default", ResolverConfig::default()), ("one region", one_region())] {
        let (_, _, stats) = settled_pile(COLS, LAYERS, SETTLE, config);
        let share = stats.asleep as f64 / stats.grains as f64;
        println!("{name}: {:.1}% asleep after {SETTLE} ticks", 100.0 * share);
        assert!(share > 0.8, "{name}: only {:.1}% asleep", 100.0 * share);
    }
}

#[test]
fn removing_the_floor_wakes_the_whole_pile() {
    let (mut world, mut resolver, stats) = settled_pile(COLS, LAYERS, SETTLE, ResolverConfig::default());
    assert!(stats.asleep > stats.grains / 2, "the pile must sleep first");
    let ticks = remove_floor(&mut world, &mut resolver, 30);
    println!("after the floor went, per tick (asleep, moved down): {ticks:?}");
    assert_eq!(ticks[0].0, 0, "every grain wakes on the first tick");
    let (_, fell) = *ticks.last().unwrap();
    assert_eq!(fell, stats.grains, "every grain has started to fall within {} ticks", ticks.len());
    // Bounded: the fall starts one block (8 layers) of the pile per tick at worst.
    assert!(ticks.len() <= LAYERS.div_ceil(8) + 2, "took {} ticks", ticks.len());
}

#[test]
fn a_fast_grain_wakes_the_grains_it_hits_and_does_not_pass() {
    let (mut world, mut resolver, stats) = settled_pile(COLS, LAYERS, SETTLE, ResolverConfig::default());
    assert!(stats.asleep > stats.grains / 2);
    let top = states_by_entity(&world).iter().map(|g| g.1.y).max().unwrap();
    latch_core::spawn!(world, Pos { x: 0, y: top + 3 * DIAMETER, z: 0 }, Vel { y: -4 * DIAMETER as i16, ..Vel::ZERO });
    let (mut woken, mut worst) = (0, 0.0f64);
    for _ in 0..5 {
        woken += run_tick(&mut world, &mut resolver).woken;
        let grains = states_by_entity(&world);
        let (shot_id, shot) = grains.iter().map(|g| (g.0, g.1)).max_by_key(|g| g.0).unwrap();
        for g in grains.iter().filter(|g| g.0 != shot_id) {
            let d = [g.1.x - shot.x, g.1.y - shot.y, g.1.z - shot.z].map(|v| v as f64);
            worst = worst.max(DIAMETER as f64 - (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
        }
    }
    println!("woken {woken}, projectile's worst overlap {:.1}% of a diameter", 100.0 * worst / DIAMETER as f64);
    assert!(woken > 0, "the impact woke nothing");
    assert!(worst < DIAMETER as f64 / 3.0, "the projectile sank into a sleeping grain by {worst} units");
}

#[test]
fn sleeping_and_waking_are_deterministic() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let (mut world, mut resolver, stats) = settled_pile(6, 20, 300, small_regions());
            let slept = state_hash(&world);
            remove_floor(&mut world, &mut resolver, 5);
            (slept, state_hash(&world), stats.asleep)
        })
    };
    let reference = run(1);
    assert!(reference.2 > 0, "nothing fell asleep");
    for threads in [2, 4, 8] {
        assert_eq!(run(threads), reference, "{threads} threads differ from 1");
    }
}
