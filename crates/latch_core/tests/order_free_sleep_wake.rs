//! Sleeping bodies are skipped by the order-free tick (`order_free/active.rs`):
//! they must still wake when something reaches them, and going back in time
//! must restore who sleeps.
//!
//! The scene: a field of single sleepers three diameters apart and a block
//! of touching sleepers three high, and a tower of three standing alone, all
//! asleep from the first tick.

mod common;

use common::sand_scene::{params_sized, Pos, Sand, Vel, DIAMETER};
use latch_core::collision::{BoxWalls, RegionResolver, ResolverConfig, ResolverStats};
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Key, Schedule, Simulation, System, TickInputs, ROLLBACK_TICKS};
use latch_core::Game;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const HALF: i32 = 60_000;
const FIELD: i32 = 8;
const BLOCK: i32 = 3;
const LAYERS: i32 = 3;

/// What the test reaches into the collision system with.
#[derive(Default)]
struct Outside {
    /// Boxes to wake sleepers in, at the next tick.
    wake: Vec<BoxWalls>,
    /// The stats of the last tick.
    stats: ResolverStats,
}

fn asleep() -> u16 {
    params_sized(DIAMETER, HALF).sleep.ticks
}

fn field_key(x: i32, z: i32) -> Key {
    Key((1_000 + (x + FIELD) * 100 + z + FIELD) as u64)
}

/// The block's sphere in column `x`, `z` (0 to 2) of layer `y` (0 is the floor).
fn block_key(x: i32, y: i32, z: i32) -> Key {
    Key((5_000 + y * 100 + x * 10 + z) as u64)
}

fn block_pos(x: i32, y: i32, z: i32) -> Pos {
    Pos::at([x * DIAMETER, DIAMETER / 2 + y * DIAMETER, z * DIAMETER])
}

/// The tower's sphere `y` (0 stands on the floor).
fn tower_key(y: i32) -> Key {
    Key((6_000 + y) as u64)
}

fn tower_pos(y: i32) -> Pos {
    Pos::at([6 * DIAMETER, DIAMETER / 2 + y * DIAMETER, 6 * DIAMETER])
}

fn sleeping() -> Vel {
    Vel { rest: asleep(), ..Vel::ZERO }
}

fn simulation() -> (Simulation, Arc<Mutex<Outside>>) {
    let outside = Arc::new(Mutex::new(Outside::default()));
    let shared = outside.clone();
    let config = ResolverConfig { order_free: true, ..ResolverConfig::default() };
    let mut resolver = RegionResolver::new(params_sized(DIAMETER, HALF), config);
    let system = System::new("collision").reads::<Key>().writes::<Pos>().writes::<Vel>().looks_up::<Pos>().looks_up::<Vel>().run_world_with_copies(
        move |world, copies, _| {
            let mut outside = shared.lock().unwrap();
            for area in outside.wake.drain(..) {
                resolver.wake_box(area);
            }
            outside.stats = resolver.run_with_copies::<Sand>(world, copies)?;
            Ok(())
        },
    );
    let mut sim = Simulation::new(Schedule::build(vec![system]).unwrap(), 1);
    let mut spawn = |key: Key, pos: Pos| sim.spawn(key, EntityBuilder::new().with(pos).with(sleeping())).unwrap();
    for x in -FIELD..FIELD {
        for z in -FIELD..FIELD {
            // Leave room for the block in the middle.
            if !(-2..=3).contains(&x) || !(-2..=3).contains(&z) {
                spawn(field_key(x, z), Pos::at([x * 3 * DIAMETER, DIAMETER / 2, z * 3 * DIAMETER]));
            }
        }
    }
    for y in 0..LAYERS {
        for x in 0..BLOCK {
            for z in 0..BLOCK {
                spawn(block_key(x, y, z), block_pos(x, y, z));
            }
        }
    }
    for y in 0..LAYERS {
        spawn(tower_key(y), tower_pos(y));
    }
    (sim, outside)
}

fn state(sim: &Simulation) -> BTreeMap<Key, (Pos, Vel)> {
    sim.keys().into_iter().filter_map(|key| Some((key, (sim.get::<Pos>(key)?, sim.get::<Vel>(key)?)))).collect()
}

fn is_asleep(sim: &Simulation, key: Key) -> bool {
    sim.get::<Vel>(key).unwrap().rest == asleep()
}

fn ticks(sim: &mut Simulation, count: usize) {
    for _ in 0..count {
        sim.tick(&TickInputs::new()).unwrap();
    }
}

/// The game sets a sphere's velocity (and so wakes it).
fn push(key: Key, x: i16, z: i16) -> TickInputs {
    let mut inputs = TickInputs::new();
    inputs.set(key, Vel { x, y: 0, z, ..Vel::ZERO });
    inputs
}

/// Nothing moves: nothing changes, and no pair is searched.
#[test]
fn a_sleeping_world_stays_as_it_is() {
    let (mut sim, outside) = simulation();
    let before = state(&sim);
    ticks(&mut sim, 40);
    assert_eq!(state(&sim), before);
    let stats = outside.lock().unwrap().stats;
    assert_eq!((stats.asleep, stats.contacts, stats.woken), (before.len(), 0, 0));
}

/// One sphere far from the block moves: the block is neither searched nor
/// solved (its 54 touching pairs are not listed), and stays as it is.
#[test]
fn sleepers_far_from_what_moves_are_not_searched() {
    let (mut sim, outside) = simulation();
    let before = state(&sim);
    let mover = field_key(-FIELD, -FIELD);
    sim.tick(&push(mover, 30, 0)).unwrap();
    for _ in 0..20 {
        let stats = outside.lock().unwrap().stats;
        assert!(stats.contacts < 4, "{} pairs searched", stats.contacts);
        ticks(&mut sim, 1);
    }
    let after = state(&sim);
    assert_ne!(after[&mover].0, before[&mover].0);
    assert!(before.iter().all(|(key, was)| *key == mover || after[key] == *was));
}

/// A sphere rolls into a sleeper: the sleeper is struck and moves, and it
/// is awake afterwards. Sleepers it does not reach stay asleep.
#[test]
fn a_contact_wakes_a_sleeper() {
    let (mut sim, _) = simulation();
    let (mover, target, bystander) = (field_key(-FIELD, 5), field_key(-FIELD + 1, 5), field_key(-FIELD + 3, 5));
    let before = state(&sim);
    sim.tick(&push(mover, 400, 0)).unwrap();
    let mut struck_at = None;
    for tick in 0..40 {
        ticks(&mut sim, 1);
        if struck_at.is_none() && state(&sim)[&target].0 != before[&target].0 {
            struck_at = Some(tick);
            assert!(!is_asleep(&sim, target));
        }
    }
    assert!(struck_at.is_some(), "the sleeper was never moved");
    assert!(sim.get::<Pos>(target).unwrap().x > before[&target].0.x + DIAMETER / 4);
    assert_eq!(state(&sim)[&bystander], before[&bystander]);
}

/// The sphere under a column is pushed away: the two above it wake and
/// come down, though nothing struck them.
#[test]
fn a_moved_support_wakes_what_lay_on_it() {
    let (mut sim, _) = simulation();
    let before = state(&sim);
    // A corner column, pushed outward so that nothing is in its way.
    sim.tick(&push(block_key(0, 0, 0), -300, -300)).unwrap();
    ticks(&mut sim, 80);
    let after = state(&sim);
    for y in 1..LAYERS {
        let key = block_key(0, y, 0);
        assert!(after[&key].0.y < before[&key].0.y - DIAMETER / 2, "layer {y} did not come down: {:?}", after[&key]);
    }
    // The far corner column was not disturbed.
    for y in 0..LAYERS {
        assert_eq!(after[&block_key(2, y, 2)], before[&block_key(2, y, 2)], "layer {y}");
    }
}

/// The lowest sphere of the tower is taken out of the world, and the game
/// says where (a wake box): the two above it wake and fall. Without the box
/// they stay, as before: nothing in the world tells a sleeper that an
/// entity went.
#[test]
fn a_removed_support_wakes_what_lay_on_it() {
    let (mut sim, outside) = simulation();
    let before = state(&sim);
    sim.despawn(tower_key(0)).unwrap();
    ticks(&mut sim, 5);
    assert_eq!(state(&sim)[&tower_key(1)], before[&tower_key(1)]);
    let at = tower_pos(0);
    let r = DIAMETER;
    outside.lock().unwrap().wake.push(BoxWalls { min: [at.x - r, at.y - r, at.z - r], max: [at.x + r, at.y + r, at.z + r] });
    ticks(&mut sim, 80);
    let after = state(&sim);
    for y in 1..LAYERS {
        let key = tower_key(y);
        assert!(after[&key].0.y <= before[&key].0.y - DIAMETER / 2, "sphere {y} did not fall: {:?}", after[&key]);
    }
    assert_eq!(after[&block_key(2, 0, 2)], before[&block_key(2, 0, 2)]);
}

/// The game gives a sleeper in the middle of the block's top layer a
/// velocity: it moves, and the sleepers in its way are struck.
#[test]
fn an_outside_impulse_wakes_a_sleeper_and_those_it_hits() {
    let (mut sim, _) = simulation();
    let before = state(&sim);
    let (pushed, hit) = (block_key(1, LAYERS - 1, 1), block_key(2, LAYERS - 1, 1));
    sim.tick(&push(pushed, 500, 0)).unwrap();
    ticks(&mut sim, 60);
    let after = state(&sim);
    assert!(after[&pushed].0.x > before[&pushed].0.x);
    assert!(after[&hit].0.x > before[&hit].0.x, "the neighbour was not moved: {:?}", after[&hit]);
    // The field far away never noticed.
    assert_eq!(after[&field_key(-FIELD, -FIELD)], before[&field_key(-FIELD, -FIELD)]);
}

/// What the game is told, and at which tick it is stamped.
fn script() -> Vec<(u64, Key, Vel)> {
    let vel = |x: i16, z: i16| Vel { x, y: 0, z, ..Vel::ZERO };
    vec![
        // A field sphere is rolled into its neighbours.
        (4, field_key(-FIELD, 5), vel(400, 0)),
        // The support of a column is pushed out.
        (12, block_key(0, 0, 0), vel(-300, -300)),
        // An impulse on a sleeper in the block's top layer.
        (25, block_key(1, LAYERS - 1, 1), vel(500, 0)),
        // And one on a sphere that an earlier input has already woken.
        (33, block_key(0, 1, 0), vel(0, 350)),
    ]
}

/// Run 70 ticks; every input of the script reaches the game `late` ticks
/// after its tick. Returns the hash of every tick as last computed, who was
/// asleep after it, and how many ticks were run again.
fn play(late: u64) -> (Vec<u64>, Vec<usize>, u64) {
    let (sim, _) = simulation();
    let mut game = Game::from_simulation(sim);
    let mut hashes: BTreeMap<u64, (u64, usize)> = BTreeMap::new();
    let mut again = 0;
    for now in 0..70u64 {
        for (tick, key, vel) in script() {
            if tick + late == now {
                game.input_at(tick, key, vel).unwrap();
            }
        }
        game.step_observed(
            |_, _| {},
            |tick, sim| {
                let sleepers = sim.keys().into_iter().filter(|&key| is_asleep(sim, key)).count();
                again += u64::from(hashes.insert(tick, (sim.state_hash(), sleepers)).is_some());
            },
        )
        .unwrap();
    }
    let (hashes, sleepers) = hashes.into_values().unzip();
    (hashes, sleepers, again)
}

/// Inputs that arrive late make the game go back and run ticks again. The
/// ticks run again start from the sleep state of their time (a sphere that
/// an input woke is asleep again before that input's tick) and wake the
/// same bodies the same way: every tick ends with the bits of a game that
/// got all inputs on time.
#[test]
fn sleep_and_waking_survive_rollback() {
    let (on_time, sleepers, again) = play(0);
    assert_eq!(again, 0);
    let all = sleepers[0];
    // The script wakes bodies, and they go back to sleep in the end.
    let fewest = *sleepers.iter().min().unwrap();
    assert!(fewest + 5 < all, "{sleepers:?}");
    assert!(sleepers[3] == all && sleepers[69] > fewest, "{sleepers:?}");
    for late in [1, 5, ROLLBACK_TICKS] {
        let (hashes, late_sleepers, again) = play(late);
        assert!(again >= 4 * late, "late {late}: only {again} ticks run again");
        let differs = (0..hashes.len()).find(|&t| hashes[t] != on_time[t]);
        assert_eq!(differs, None, "late {late}");
        assert_eq!(late_sleepers, sleepers, "late {late}");
    }
}

/// Going back without any change gives every tick again, bit for bit, also
/// across ticks in which sleepers were struck and woken.
#[test]
fn ticks_run_again_give_the_same_bits() {
    let (sim, _) = simulation();
    let mut game = Game::from_simulation(sim);
    for (tick, key, vel) in script() {
        game.input_at(tick, key, vel).unwrap();
    }
    let mut first: BTreeMap<u64, u64> = BTreeMap::new();
    let mut compared = 0;
    for now in 0..60u64 {
        if now >= ROLLBACK_TICKS && now % 7 == 0 {
            game.rerun_from(now - ROLLBACK_TICKS).unwrap();
        }
        game.step_observed(
            |_, _| {},
            |tick, sim| {
                let hash = sim.state_hash();
                if let Some(was) = first.insert(tick, hash) {
                    assert_eq!(was, hash, "tick {tick} run again");
                    compared += 1;
                }
            },
        )
        .unwrap();
    }
    assert!(compared > 60, "{compared}");
}
