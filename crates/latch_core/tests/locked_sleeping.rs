//! Locked sleeping: a sleeping pile that loses its floor falls as one body
//! in free fall with no solving inside, stops as one body, and comes apart
//! into ordinary grains without gaining overlap or energy.

mod common;

use common::limits_scene::params_for;
use common::locked_scene::*;
use common::sand_scene::*;
use common::sim_tick::run_tick;
use latch_core::collision::{RegionResolver, ResolverConfig};
use latch_core::ecs::World;
use latch_core::scheduler::Key;

const COLS: usize = 8;
const LAYERS: usize = 20;
const GRAINS: usize = COLS * COLS * LAYERS;
const LIMIT: usize = 2_000;

#[test]
fn it_is_off_by_default() {
    assert!(!ResolverConfig::default().lock_sleeping);
    let config = ResolverConfig {
        lock_sleeping: false,
        ..locked_config()
    };
    let (mut world, mut resolver) = sleeping_pile(COLS, LAYERS, config, LIMIT);
    lower_floor(&mut resolver, 30);
    let stats = run_tick(&mut world, &mut resolver);
    assert_eq!(
        (stats.asleep, stats.woken),
        (0, GRAINS),
        "without it every grain wakes"
    );
    assert!(resolver.locked_clusters().is_empty());
}

#[test]
fn a_pile_without_floor_falls_as_one_body_in_free_fall() {
    let (mut world, mut resolver) = sleeping_pile(COLS, LAYERS, locked_config(), LIMIT);
    let start = states_by_entity(&world);
    let clusters = resolver.locked_clusters();
    assert_eq!(
        clusters.iter().map(|c| c.grains as usize).sum::<usize>(),
        GRAINS
    );
    assert!(clusters.iter().any(|c| c.grains as usize > GRAINS * 9 / 10));
    assert!(clusters.iter().all(|c| c.velocity == [0; 3]));
    // Named by its smallest key, and listed in that order.
    assert_eq!(clusters[0].key, u64::from(start[0].0));

    lower_floor(&mut resolver, 60);
    for tick in 1..=60i32 {
        let stats = run_tick(&mut world, &mut resolver);
        assert_eq!(
            (stats.falling, stats.asleep),
            (GRAINS, GRAINS),
            "tick {tick}"
        );
        assert_eq!(
            (stats.contacts, stats.grain_solves),
            (0, 0),
            "tick {tick}: solving inside"
        );
        // Semi-implicit free fall, the same whole number for every grain.
        let fallen = i32::from(GRAVITY) * tick * (tick + 1) / 2;
        let now = states_by_entity(&world);
        assert!(
            moves(&start, &now).iter().all(|m| *m == [0, fallen, 0]),
            "tick {tick}"
        );
        assert!(now
            .iter()
            .all(|g| i32::from(g.2.y) == i32::from(GRAVITY) * tick));
    }
}

#[test]
fn landing_unlocks_without_new_overlap_or_energy() {
    let (mut world, mut resolver) = sleeping_pile(COLS, LAYERS, locked_config(), LIMIT);
    let overlap = worst_overlap(&world);
    lower_floor(&mut resolver, 60);
    let floor = resolver.params().walls.min[1];
    let mut before_impact = 0.0;
    let mut unlocked = 0;
    for _ in 0..100 {
        before_impact = kinetic_energy(&world);
        unlocked = run_tick(&mut world, &mut resolver).unlocked;
        if unlocked > 0 {
            break;
        }
    }
    assert_eq!(unlocked, GRAINS, "the whole cluster unlocks when it lands");
    assert_eq!(kinetic_energy(&world), 0.0, "it stops as one body");
    assert_eq!(
        worst_overlap(&world),
        overlap,
        "stopping moves no grain against another"
    );
    assert_eq!(
        states_by_entity(&world).iter().map(|g| g.1.y).min(),
        Some(floor),
        "it stands on the floor"
    );

    let (mut worst, mut energy) = (0.0f64, 0.0f64);
    let mut asleep = 0;
    for _ in 0..LIMIT {
        asleep = run_tick(&mut world, &mut resolver).asleep;
        worst = worst.max(worst_overlap(&world));
        energy = energy.max(kinetic_energy(&world));
        if asleep > GRAINS * 95 / 100 {
            break;
        }
    }
    println!(
        "overlap {overlap:.1}% before, worst {worst:.1}% after; energy {before_impact:.0} before impact, at most {energy:.0} after"
    );
    assert!(
        energy < 0.01 * before_impact,
        "energy came back after the unlock: {energy} of {before_impact}"
    );
    assert!(worst < 15.0, "worst overlap after landing {worst:.1}%");
    // Not 100%: a few grains may keep jiggling, as without locking.
    assert!(
        asleep > GRAINS * 95 / 100,
        "the landed pile locks again, {asleep} of {GRAINS} asleep"
    );
}

/// Every tick's state hash through settling, the fall, a shot into the
/// falling block, the landing and the first ticks after it.
fn hashes(threads: usize, keep_resolver: bool) -> Vec<u64> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let (mut world, mut resolver) = sleeping_pile(6, 12, locked_small_regions(), LIMIT);
        lower_floor(&mut resolver, 40);
        let mut out = Vec::new();
        for tick in 0..90 {
            if tick == 65 {
                // Lands on the pile after it came down.
                latch_core::spawn!(
                    world,
                    Pos {
                        x: 0,
                        y: 10 * DIAMETER,
                        z: 0
                    },
                    Vel {
                        y: -3_000,
                        ..Vel::ZERO
                    }
                );
            }
            if !keep_resolver {
                // Nothing the resolver remembers may matter.
                resolver = RegionResolver::new(*resolver.params(), *resolver.config());
            }
            run_tick(&mut world, &mut resolver);
            out.push(state_hash(&world));
        }
        out
    })
}

#[test]
fn every_run_and_thread_count_gives_the_same_state() {
    let reference = hashes(1, true);
    assert_eq!(hashes(1, true), reference, "second run");
    for threads in [2, 4, 8] {
        assert_eq!(hashes(threads, true), reference, "{threads} threads");
    }
}

#[test]
fn the_grains_alone_hold_the_state() {
    // A fresh resolver each tick (as after a rollback, or on another server)
    // gives the same result, so the cheap all-locked tick equals the full one.
    assert_eq!(hashes(4, false), hashes(4, true));
}

/// A stack on the floor and one in the air, created in either order: what
/// the resolver kept of the first world changes nothing in the second.
#[test]
fn a_used_resolver_gives_what_a_new_one_gives() {
    let params = params_for(DIAMETER, 20 * DIAMETER);
    let asleep = Vel {
        rest: params.sleep.ticks,
        ..Vel::ZERO
    };
    let mut used = RegionResolver::new(params, locked_config());
    for heights in [[0, 30], [30, 0]] {
        let (mut world, mut again) = (World::new(), World::new());
        for n in 0..36 {
            let (stack, layer) = (n / 18, n % 18 / 9);
            let pos = Pos {
                x: n % 3 * DIAMETER,
                y: DIAMETER / 2 + (heights[stack as usize] + layer) * DIAMETER,
                z: n % 9 / 3 * DIAMETER,
            };
            latch_core::spawn!(world, pos, asleep);
            latch_core::spawn!(again, pos, asleep);
        }
        let mut new = RegionResolver::new(params, locked_config());
        for _ in 0..30 {
            assert_eq!(run_tick(&mut world, &mut used), run_tick(&mut again, &mut new));
            assert_eq!(state_hash(&world), state_hash(&again));
        }
    }
}

#[test]
fn a_grain_hitting_a_falling_block_frees_only_the_grains_around_it() {
    let (mut world, mut resolver) = sleeping_pile(COLS, LAYERS, locked_config(), LIMIT);
    let top = states_by_entity(&world)
        .iter()
        .map(|g| g.1.y)
        .max()
        .unwrap();
    lower_floor(&mut resolver, 500);
    for _ in 0..5 {
        run_tick(&mut world, &mut resolver);
    }
    latch_core::spawn!(
        world,
        Pos {
            x: 0,
            y: top + 2 * DIAMETER,
            z: 0
        },
        Vel {
            y: -4_000,
            ..Vel::ZERO
        }
    );
    let mut first = 0;
    for tick in 0..80 {
        let stats = run_tick(&mut world, &mut resolver);
        if first == 0 && stats.unlocked > 0 {
            first = stats.unlocked;
            assert!(
                tick < 5 && first < 100,
                "tick {tick}: the hit freed {first} grains"
            );
        }
    }
    // Freed grains bump into the block and free a few more; its core stays.
    let core = resolver
        .locked_clusters()
        .iter()
        .map(|c| c.grains)
        .max()
        .unwrap_or(0);
    println!("the hit freed {first} grains; 80 ticks later {core} of {GRAINS} still fall as one");
    assert!(first > 5 && core as usize > GRAINS / 4);
}

#[test]
fn loose_grains_fall_and_stop_with_the_block() {
    let (mut world, mut resolver) = sleeping_pile(COLS, LAYERS, locked_config(), LIMIT);
    let top = states_by_entity(&world)
        .iter()
        .map(|g| g.1.y)
        .max()
        .unwrap();
    // Three grains dropped on the sleeping pile, given time to come to lie on it.
    for x in [-2, 0, 2] {
        latch_core::spawn!(
            world,
            Pos {
                x: x * DIAMETER,
                y: top + DIAMETER,
                z: 0
            },
            Vel::ZERO
        );
    }
    let mut asleep = 0;
    for _ in 0..20 {
        asleep = run_tick(&mut world, &mut resolver).asleep;
    }
    assert!(
        asleep > GRAINS * 3 / 4 && asleep < GRAINS,
        "some grains awake, most asleep: {asleep}"
    );
    lower_floor(&mut resolver, 200);
    for tick in 1..=80i32 {
        let stats = run_tick(&mut world, &mut resolver);
        // Grains that bump the block may free a few of its grains, never all.
        assert!(
            stats.falling > asleep * 7 / 10,
            "tick {tick}: {} of {asleep} still locked",
            stats.falling
        );
    }
    // Loose grains fall at the same speed: in flight nothing brakes them.
    let free_fall = 80 * i32::from(GRAVITY);
    let slowest = states_by_entity(&world)
        .iter()
        .map(|g| i32::from(g.2.y))
        .max()
        .unwrap();
    assert!(
        slowest <= free_fall * 9 / 10,
        "slowest grain {slowest}, free fall {free_fall}"
    );

    // They also stop with the block instead of being crushed under it.
    let mut overlap = 0.0f64;
    while run_tick(&mut world, &mut resolver).falling > 0 {}
    for _ in 0..20 {
        overlap = overlap.max(worst_overlap(&world));
        run_tick(&mut world, &mut resolver);
    }
    println!("worst overlap in the 20 ticks after landing {overlap:.1}%");
    assert!(overlap < 33.0);
}

#[test]
fn separate_piles_are_separate_clusters_and_one_lands_on_the_other() {
    // Two stacks of sleeping grains, one resting on the floor, one hanging
    // in the air above it: the upper one has no support and falls.
    let config = locked_config();
    let params = params_for(DIAMETER, 20 * DIAMETER);
    let asleep = Vel {
        rest: params.sleep.ticks,
        ..Vel::ZERO
    };
    let mut world = World::new();
    for (base, layers) in [(DIAMETER / 2, 3), (30 * DIAMETER, 4)] {
        for layer in 0..layers {
            for k in 0..25 {
                let (x, z) = ((k % 5) * DIAMETER, (k / 5) * DIAMETER);
                latch_core::spawn!(
                    world,
                    Pos {
                        x,
                        y: base + layer * DIAMETER,
                        z
                    },
                    asleep
                );
            }
        }
    }
    let mut resolver = RegionResolver::new(params, config);
    run_tick(&mut world, &mut resolver);
    let found: Vec<_> = resolver
        .locked_clusters()
        .iter()
        .map(|c| (c.grains, c.velocity))
        .collect();
    assert_eq!(found, [(75, [0; 3]), (100, [0, GRAVITY, 0])]);
    let mut landed = false;
    for _ in 0..200 {
        let stats = run_tick(&mut world, &mut resolver);
        landed |= stats.unlocked == 100;
        assert!(worst_overlap(&world) < 10.0);
    }
    assert!(landed, "the upper pile never landed on the lower one");
    let highest = states_by_entity(&world)
        .iter()
        .map(|g| g.1.y)
        .max()
        .unwrap();
    assert!(
        highest <= 7 * DIAMETER,
        "it stands on the lower pile, top at {highest}"
    );
}

#[test]
fn a_small_cluster_does_not_break_up_a_large_one_in_the_air() {
    // A block of sleeping grains already falling, right above a single
    // sleeping grain that has only just lost its support.
    let params = params_for(DIAMETER, 20 * DIAMETER);
    let rest = params.sleep.ticks;
    let mut world = World::new();
    for k in 0..1_000 {
        let pos = Pos {
            x: (k % 10) * DIAMETER,
            y: (500 + k / 100) * DIAMETER,
            z: (k / 10 % 10) * DIAMETER,
        };
        let falling = Vel {
            x: 0,
            y: -1_000,
            z: 0,
            rest,
            ..Vel::ZERO
        };
        latch_core::spawn!(world, pos, falling);
    }
    let below = Pos {
        x: 4 * DIAMETER,
        y: 499 * DIAMETER - 500,
        z: 4 * DIAMETER,
    };
    latch_core::spawn!(world, below, Vel { rest, ..Vel::ZERO });
    let mut resolver = RegionResolver::new(params, locked_config());
    let first = run_tick(&mut world, &mut resolver);
    assert!(first.unlocked > 1 && first.unlocked < 50, "{first:?}");
    assert!(first.falling > 950, "{first:?}");
}

#[test]
fn clusters_are_named_by_the_smallest_key_not_by_row() {
    let params = params_for(DIAMETER, 20 * DIAMETER);
    let asleep = Vel {
        rest: params.sleep.ticks,
        ..Vel::ZERO
    };
    let names = |order: &[u64]| {
        let mut world = World::new();
        for &k in order {
            // Keys 100..105 form one row of touching grains, 200..205 another.
            let (x, z) = ((k % 100) as i32 * DIAMETER, (k / 100) as i32 * 5 * DIAMETER);
            latch_core::spawn!(
                world,
                Key(k),
                Pos {
                    x,
                    y: DIAMETER / 2,
                    z
                },
                asleep
            );
        }
        let mut resolver = RegionResolver::new(params, locked_config());
        run_tick(&mut world, &mut resolver);
        resolver
            .locked_clusters()
            .iter()
            .map(|c| (c.key, c.grains))
            .collect::<Vec<_>>()
    };
    let forward: Vec<u64> = (100..105).chain(200..205).collect();
    let backward: Vec<u64> = forward.iter().rev().copied().collect();
    assert_eq!(names(&forward), [(100, 5), (200, 5)]);
    assert_eq!(names(&backward), names(&forward));
}
