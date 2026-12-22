//! Several servers give, tick by tick, the bits of one server: bodies that
//! cross a border, collide across it and rest on it, and inputs that come
//! late to either side.

mod common;

use common::grains::*;
use common::sand_scene::{Pos, Vel, DIAMETER};
use common::*;
use latch_core::scheduler::ROLLBACK_TICKS;
use latch_core::Key;
use latch_net::authority::AuthorityMap;
use latch_net::cell::CellGrid;
use latch_net::territory::Territory;
use latch_net::NodeId;

const BALL: Key = Key(1);

fn on_time(tick: u64, x: i16) -> Given<Vel> {
    Given {
        tick,
        key: BALL,
        value: moving(x),
        late: 0,
        to: (tick % 2) as usize,
    }
}

#[test]
fn a_body_crosses_back_and_forth() {
    let case = Case {
        scene: &|| vec![(BALL, grain([-3_000, 0, 0], moving(700)))],
        schedule: &|| schedule(space()),
        inputs: (1..12)
            .map(|n| on_time(n * 15, if n % 2 == 0 { 700 } else { -700 }))
            .collect(),
        ticks: 180,
    };
    let alone = case.alone();
    let split = case.split(2, &two_cells(rule(space())));
    assert_eq!(first_difference(&alone, &split), None);
    let owners = owners(&split, BALL, |log| &log.settled);
    assert!(changes(&owners) >= 11, "{owners:?}");
    // The new owner has it from the first tick that starts across the
    // border: replay the way it goes and compare.
    let (mut x, mut speed) = (-3_000, 700);
    for (tick, &owner) in owners.iter().enumerate() {
        if let Some(input) = case.inputs.iter().find(|i| i.tick == tick as u64) {
            speed = i32::from(input.value.x);
        }
        assert_eq!(owner, usize::from(x >= 0), "tick {tick}, x {x}");
        x += speed;
    }
    let last = split.iter().find_map(|s| s.game.get::<Pos>(BALL));
    assert_eq!(last.unwrap().x, x);
}

#[test]
fn two_bodies_collide_across_the_border() {
    let (left, right) = (Key(1), Key(2));
    let case = Case::<Vel> {
        scene: &|| {
            vec![
                (left, grain([-6_000, 0, 0], moving(400))),
                (right, grain([6_000, 0, 300], moving(-400))),
            ]
        },
        schedule: &|| schedule(space()),
        inputs: Vec::new(),
        ticks: 60,
    };
    let alone = case.alone();
    let split = case.split(2, &two_cells(rule(space())));
    assert_eq!(first_difference(&alone, &split), None);
    // They did meet, and neither had crossed when they did.
    let speed = alone.game.get::<Vel>(left).unwrap();
    assert_ne!(speed, moving(400));
    let blind = case.split(2, &two_cells(0));
    let hit = first_difference(&alone, &blind).expect("without copies they pass through");
    for (key, side) in [(left, 0), (right, 1)] {
        let owners = owners(&split, key, |log| &log.settled);
        assert!(owners[..=hit as usize].iter().all(|&o| o == side));
    }
}

#[test]
fn a_pile_rests_on_the_border() {
    let case = Case::<Vel> {
        scene: &|| block(50, 3, 6, 5),
        schedule: &|| schedule(floor()),
        inputs: Vec::new(),
        ticks: 500,
    };
    let margin = rule(floor());
    let alone = case.alone();
    let split = case.split(2, &two_cells(margin));
    assert_eq!(first_difference(&alone, &split), None);

    let sims: Vec<_> = split.iter().map(|s| s.game.simulation()).collect();
    let states: Vec<_> = sims
        .iter()
        .flat_map(|sim| {
            sim.keys()
                .into_iter()
                .map(|k| (sim.get::<Pos>(k), sim.get::<Vel>(k)))
        })
        .map(|(pos, vel)| (pos.unwrap(), vel.unwrap()))
        .collect();
    let asleep = |v: &Vel| v.rest >= floor().sleep.ticks;
    let sleepers = states.iter().filter(|(_, v)| asleep(v)).count();
    let at_border = states
        .iter()
        .filter(|(p, _)| p.x.abs() < DIAMETER && p.y > 2 * DIAMETER);
    println!(
        "margin {margin}; {sleepers} of {} asleep, {} high up at the border, {} + {} copies held",
        states.len(),
        at_border.clone().count(),
        sims[0].ghost_count(),
        sims[1].ghost_count()
    );
    assert!(sleepers * 10 > states.len() * 9, "it came to rest");
    assert!(at_border.count() >= 3, "it lies on the border");
    // Not everything was copied, and less than the rule is not enough.
    assert!(sims[0].ghost_count() < sims[1].entity_count());
    let thin = case.split(2, &two_cells(DIAMETER as u32));
    assert!(first_difference(&alone, &thin).is_some());
}

/// A late input reaches ticks in which the body changed server. Once it
/// undoes a hand-over that already happened, once it makes one in the past.
#[test]
fn a_hand_over_inside_a_rollback() {
    for (speed, late_speed, before, after) in [(600, 0, 1, 0), (0, 600, 0, 1)] {
        for to in [0, 1] {
            let case = Case {
                scene: &|| vec![(BALL, grain([-3_000, 0, 0], moving(speed)))],
                schedule: &|| schedule(space()),
                inputs: vec![Given {
                    tick: 3,
                    key: BALL,
                    value: moving(late_speed),
                    late: 12,
                    to,
                }],
                ticks: 30,
            };
            let alone = case.alone();
            let split = case.split(2, &two_cells(rule(space())));
            assert_eq!(first_difference(&alone, &split), None);
            for server in &split {
                let rollbacks = server.game.rollbacks();
                assert_eq!((rollbacks.count, rollbacks.deepest), (1, 12));
            }
            // At tick 14, before the input was there and after.
            assert_eq!(owners(&split, BALL, |log| &log.first)[14], before);
            assert_eq!(owners(&split, BALL, |log| &log.settled)[14], after);
        }
    }
}

/// The main comparison: a strip of grains shoved about, each shove given to
/// one of the servers, whoever owns the grain, 0 to 16 ticks late.
#[test]
fn late_shoves_on_either_side_over_several_seeds() {
    const GRAINS: (i32, i32) = (80, 3);
    const TICKS: u64 = 120;
    for seed in [1, 7, 42, 2026, 90210] {
        let count = (GRAINS.0 * GRAINS.1) as u64;
        let case = Case {
            scene: &|| block(GRAINS.0, GRAINS.1, 1, seed),
            schedule: &|| schedule(floor()),
            inputs: shoves(seed, (GRAINS.0 as u64, count), TICKS, 2, ROLLBACK_TICKS),
            ticks: TICKS,
        };
        assert!(case.inputs.iter().any(|i| i.late == ROLLBACK_TICKS));
        let alone = case.alone();
        assert!(fastest(&alone) < f64::from(MAX_STEP));
        let split = case.split(2, &two_cells(rule(floor())));
        assert_eq!(first_difference(&alone, &split), None, "seed {seed}");
        let [a, b] = &split[..] else { unreachable!() };
        // Both went back at the same times, also for what only one was told.
        assert_eq!(a.game.rollbacks(), b.game.rollbacks());
        assert!(a.game.rollbacks().count > 30);
        assert_eq!(a.traffic.handed_out, b.traffic.handed_in);
        assert_eq!(b.traffic.handed_out, a.traffic.handed_in);
        // Changes of owner after the first exchange sorted the scene.
        let crossings: usize = (1..=count)
            .map(|key| changes(&owners(&split, Key(key), |log| &log.settled)))
            .sum();
        println!(
            "seed {seed}: {} shoves, {:?}, {crossings} crossings, copies per tick {} of {count}",
            case.inputs.len(),
            a.game.rollbacks(),
            (a.traffic.copies_held + b.traffic.copies_held) / a.traffic.exchanges
        );
        assert!(crossings >= 5, "seed {seed}");
        // The comparison can fail: copies of one diameter are too few.
        let thin = case.split(2, &two_cells(DIAMETER as u32));
        assert!(first_difference(&alone, &thin).is_some(), "seed {seed}");
    }
}

/// Four cells meet at a corner, each with its own server.
#[test]
fn four_servers_meet_at_a_corner() {
    let corner =
        AuthorityMap::new(|cell| NodeId(u64::from(cell.x() >= 0) + 2 * u64::from(cell.z() >= 0)));
    let territory = Territory::new(corner, rule(floor())).placed_by::<Pos>();
    let case = Case {
        scene: &|| block(24, 24, 2, 3),
        schedule: &|| schedule(floor()),
        inputs: shoves(3, (24, 24 * 24 * 2), 60, 4, ROLLBACK_TICKS),
        ticks: 60,
    };
    let alone = case.alone();
    assert!(fastest(&alone) < f64::from(MAX_STEP));
    let split = case.split(4, &territory);
    assert_eq!(first_difference(&alone, &split), None);
    for server in &split {
        assert!(server.game.simulation().entity_count() > 200);
        assert!(server.traffic.handed_in > 0);
    }
}

/// Cells narrower than the margin, scattered over three servers as a hash
/// ring would: copies come from cells beyond the next one.
#[test]
fn any_assignment_of_cells_gives_the_same_game() {
    let scattered = AuthorityMap::new(|cell| NodeId(cell.x().rem_euclid(3) as u64));
    let margin = rule(floor());
    let grid = CellGrid::units(margin as i32 / 2);
    let territory = Territory::new(scattered, margin)
        .placed_by::<Pos>()
        .with_grid(grid);
    let case = Case {
        scene: &|| block(80, 3, 1, 9),
        schedule: &|| schedule(floor()),
        inputs: shoves(9, (80, 240), 80, 3, ROLLBACK_TICKS),
        ticks: 80,
    };
    let split = case.split(3, &territory);
    assert_eq!(first_difference(&case.alone(), &split), None);
}

/// Bullets spawned and despawned every tick, regeneration with seeded
/// chance, walkers steered by late inputs; no contacts.
#[test]
fn game_logic_with_spawns_at_the_border() {
    use common::logic_game::{self as logic, Thrust};
    const WALKERS: usize = 600;
    let map = AuthorityMap::two_cells(NodeId(0), NodeId(1));
    let territory = Territory::new(map, 1_000).placed_by::<logic::Pos>();
    for seed in [3, 11, 2026] {
        let mut next = logic::lcg(seed);
        let inputs = (0..90).flat_map(|tick| (0..3).map(move |n| (tick, n)));
        let inputs = inputs.map(|(tick, n)| Given {
            tick,
            // Three thirds of the walkers: no two for the same one.
            key: logic::walker_key(3 * next(WALKERS as u64 / 3) as usize + n),
            value: Thrust {
                x: next(17) as i32 - 8,
                y: next(17) as i32 - 8,
            },
            late: next(ROLLBACK_TICKS + 1),
            to: next(2) as usize,
        });
        let case = Case {
            inputs: inputs.collect(),
            scene: &|| logic::scene(WALKERS, 0),
            schedule: &logic::schedule,
            ticks: 90,
        };
        let split = case.split(2, &territory);
        assert_eq!(first_difference(&case.alone(), &split), None, "seed {seed}");
        assert!(split.iter().all(|s| s.traffic.handed_out > 20));
    }
}
