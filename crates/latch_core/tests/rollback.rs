//! Proof for rollback on one server: intents that arrive up to 16 ticks
//! after the tick they are stamped with give the same state, tick by tick,
//! as a game that got every intent on time.
//!
//! The scene is the logic game: walkers steered by inputs, bullets spawned
//! and despawned by systems every tick (so every span run again holds
//! spawns and despawns with derived keys), tethers that break, and a system
//! that emits an event per steering walker.

mod common;

use common::logic_game::*;
use latch_core::ecs::{EntityBuilder, PageBudget};
use latch_core::events::{Event, EventId};
use latch_core::scheduler::{
    EntityRecord, History, Key, Schedule, Simulation, System, TickInputs, ROLLBACK_TICKS,
};
use latch_core::Game;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

const WALKERS: usize = 600;
const TICKS: u64 = 150;

#[derive(Clone, Copy)]
struct Shout(i32);
impl Event for Shout {
    const KIND: &'static str = "test.shout";
}

/// One event per walker pushed hard to the right this tick.
fn shout() -> System {
    System::new("shout").reads::<Thrust>().each(|c| {
        let thrust = c.read::<Thrust>()?;
        for (i, t) in thrust.iter().enumerate() {
            if t.x >= 7 {
                c.emit(i, Shout(t.y))?;
            }
        }
        Ok(())
    })
}

fn game() -> Game {
    let mut systems = systems();
    systems.push(shout());
    let mut sim = Simulation::with_page_budget(
        Schedule::build(systems).unwrap(),
        0xC0FFEE,
        PageBudget::detect(),
    );
    for (key, builder) in scene(WALKERS, 6) {
        sim.spawn(key, builder).unwrap();
    }
    Game::from_simulation(sim)
}

/// An intent: at `tick`, walker `walker` sets its thrust. `late` is how
/// many ticks after `tick` it arrives.
#[derive(Clone, Copy, Debug)]
struct Intent {
    tick: u64,
    walker: usize,
    thrust: Thrust,
    late: u64,
}

/// A seeded stream: a few intents per tick, at most one per walker and
/// tick, each with a lateness of 0 to `max_late` ticks.
fn stream(seed: u64, max_late: u64) -> Vec<Intent> {
    let mut next = lcg(seed);
    let mut out = Vec::new();
    for tick in 0..TICKS - ROLLBACK_TICKS - 2 {
        let count = next(6);
        let mut used = Vec::new();
        for _ in 0..count {
            let walker = next(WALKERS as u64) as usize;
            if used.contains(&walker) {
                continue;
            }
            used.push(walker);
            out.push(Intent {
                tick,
                walker,
                thrust: Thrust {
                    x: next(17) as i32 - 8,
                    y: next(17) as i32 - 8,
                },
                late: next(max_late + 1),
            });
        }
    }
    out
}

/// What a tick left behind: the state hash, the keys alive and the events.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Outcome {
    hash: u64,
    keys: Vec<Key>,
    events: Vec<(EventId, i32)>,
}

fn outcome(sim: &Simulation) -> Outcome {
    Outcome {
        hash: sim.state_hash(),
        keys: sim.keys(),
        events: sim
            .events()
            .iter()
            .map(|e| (e.id, e.get::<Shout>().unwrap().0))
            .collect(),
    }
}

/// Run `TICKS` ticks. Each intent is handed to the game when the game's
/// next tick is `intent.tick + lateness(intent)`. A newcomer is spawned
/// between ticks at tick 40. Returns the outcome of every tick as last
/// computed, and the outcomes that were final when 16 more ticks had run.
fn run(
    intents: &[Intent],
    lateness: impl Fn(&Intent) -> u64,
) -> (Vec<Outcome>, Vec<Outcome>, Game) {
    let mut game = game();
    let mut arrivals: BTreeMap<u64, Vec<Intent>> = BTreeMap::new();
    for intent in intents {
        arrivals
            .entry(intent.tick + lateness(intent))
            .or_default()
            .push(*intent);
    }
    let mut outcomes: BTreeMap<u64, Outcome> = BTreeMap::new();
    let mut settled = Vec::new();
    for now in 0..TICKS {
        assert_eq!(game.next_tick(), now);
        if now == 40 {
            let newcomer = EntityBuilder::new()
                .with(Pos { x: 0, y: 0 })
                .with(Vel { x: 30, y: -20 })
                .with(Thrust { x: 0, y: 0 })
                .with(Health { hp: 10, max: 100 })
                .with(Spawner {
                    period: 3,
                    timer: 1,
                });
            game.spawn(Key(77), newcomer).unwrap();
        }
        for intent in arrivals.remove(&now).unwrap_or_default() {
            game.input_at(intent.tick, walker_key(intent.walker), intent.thrust)
                .unwrap_or_else(|e| panic!("{intent:?} at {now}: {e}"));
        }
        game.step_observed(
            |_, _| {},
            |tick, sim| {
                outcomes.insert(tick, outcome(sim));
            },
        )
        .unwrap();
        // Nothing can change a tick that 16 later ticks have followed.
        if now >= ROLLBACK_TICKS {
            settled.push(outcomes[&(now - ROLLBACK_TICKS)].clone());
        }
    }
    (outcomes.into_values().collect(), settled, game)
}

#[test]
fn late_intents_give_the_state_of_intents_on_time() {
    for seed in [1, 7, 42, 2026, 0xDEAD_BEEF] {
        let intents = stream(seed, ROLLBACK_TICKS);
        assert!(intents.iter().any(|i| i.late == ROLLBACK_TICKS));
        assert!(intents.iter().any(|i| i.late == 0));
        let (on_time, on_time_settled, reference) = run(&intents, |_| 0);
        assert_eq!(reference.rollbacks().count, 0);
        assert_eq!(&on_time[..on_time_settled.len()], &on_time_settled[..]);

        let (late, late_settled, game) = run(&intents, |i| i.late);
        let stats = game.rollbacks();
        assert!(stats.count > 50, "seed {seed}: {stats:?}");
        assert_eq!(stats.deepest, ROLLBACK_TICKS);
        assert_eq!(stats.refused, 0);

        for (tick, (a, b)) in late_settled.iter().zip(&on_time).enumerate() {
            assert_eq!(a.hash, b.hash, "seed {seed}: settled tick {tick} hash");
            assert_eq!(a, b, "seed {seed}: settled tick {tick}");
        }
        assert_eq!(late, on_time, "seed {seed}: final outcomes");
        assert_eq!(
            game.simulation().state_hash(),
            reference.simulation().state_hash()
        );

        // The scene did what the test is about, inside spans run again.
        let spawned = on_time
            .windows(2)
            .any(|w| w[1].keys.len() > w[0].keys.len());
        let despawned = on_time
            .windows(2)
            .any(|w| w[1].keys.len() < w[0].keys.len());
        assert!(spawned && despawned);
        assert!(on_time.iter().any(|o| !o.events.is_empty()));
        assert!(game.simulation().contains(Key(77)));
        println!(
            "seed {seed}: {} intents, {} rollbacks, {} ticks run again, history {} bytes",
            intents.len(),
            stats.count,
            stats.ticks_rerun,
            game.history().byte_len()
        );
    }
}

#[test]
fn a_late_intent_changes_what_is_spawned_and_emitted() {
    // The proof above would also pass if late intents changed nothing.
    // Here one late intent must change hashes and events of the ticks
    // after it, and only of those.
    let intent = Intent {
        tick: 60,
        walker: 5,
        thrust: Thrust { x: 8, y: -3 },
        late: 9,
    };
    let (without, _, _) = run(&[], |_| 0);
    let (with, _, game) = run(&[intent], |i| i.late);
    assert_eq!(game.rollbacks().count, 1);
    assert_eq!(game.rollbacks().ticks_rerun, 9);
    assert_eq!(&with[..60], &without[..60]);
    for tick in 60..TICKS as usize {
        assert_ne!(with[tick].hash, without[tick].hash, "tick {tick}");
    }
    // Thrust stays set, so the walker shouts once per tick from tick 60 on:
    // each tick's events exist once, with the tick they belong to.
    for (tick, outcome) in with.iter().enumerate().skip(60) {
        let mine: Vec<_> = outcome
            .events
            .iter()
            .filter(|(id, _)| id.entity == walker_key(5))
            .collect();
        assert_eq!(mine.len(), 1, "tick {tick}");
        assert_eq!(mine[0].0.tick, tick as u64);
        assert_eq!(mine[0].1, -3);
    }
}

#[test]
fn the_window_ends_after_sixteen_ticks() {
    let at_edge = Intent {
        tick: 50,
        walker: 3,
        thrust: Thrust { x: 8, y: 8 },
        late: ROLLBACK_TICKS,
    };
    let (on_time, _, _) = run(&[at_edge], |_| 0);
    let (late, _, game) = run(&[at_edge], |i| i.late);
    assert_eq!(late, on_time);
    assert_eq!(game.rollbacks().deepest, ROLLBACK_TICKS);

    // One tick older: refused, and the game is as if it never came.
    let (without, _, _) = run(&[], |_| 0);
    let mut game = game_at(50 + ROLLBACK_TICKS + 1);
    let before = game.simulation().state_hash();
    let refused = game
        .input_at(50, walker_key(3), Thrust { x: 8, y: 8 })
        .unwrap_err();
    assert_eq!((refused.tick, refused.next), (50, 67));
    assert_eq!(refused.oldest, Some(51));
    assert_eq!(game.oldest_open_tick(), 51);
    assert!(game.inputs_at(50).is_err());
    assert_eq!(game.rollbacks().refused, 2);
    assert_eq!(game.pending_rerun(), None);
    assert_eq!(game.simulation().state_hash(), before);
    while game.next_tick() < TICKS {
        game.step().unwrap();
        let tick = game.next_tick() - 1;
        assert_eq!(
            game.simulation().state_hash(),
            without[tick as usize].hash,
            "tick {tick}"
        );
    }
    assert_eq!(game.rollbacks().count, 0);

    // The oldest tick held is accepted.
    let mut game = game_at(67);
    game.input_at(51, walker_key(3), Thrust { x: 8, y: 8 })
        .unwrap();
    assert_eq!(game.pending_rerun(), Some(51));
    game.step().unwrap();
    assert_eq!(game.rollbacks().deepest, ROLLBACK_TICKS);
}

/// The scene of `run` without intents, stepped to `tick`.
fn game_at(tick: u64) -> Game {
    let mut game = game();
    while game.next_tick() < tick {
        if game.next_tick() == 40 {
            let newcomer = EntityBuilder::new()
                .with(Pos { x: 0, y: 0 })
                .with(Vel { x: 30, y: -20 })
                .with(Thrust { x: 0, y: 0 })
                .with(Health { hp: 10, max: 100 })
                .with(Spawner {
                    period: 3,
                    timer: 1,
                });
            game.spawn(Key(77), newcomer).unwrap();
        }
        game.step().unwrap();
    }
    game
}

#[test]
fn several_late_intents_in_one_frame_cost_one_rerun() {
    let mut game = game_at(30);
    for (tick, walker) in [(25, 1), (20, 2), (28, 3), (20, 4)] {
        game.input_at(tick, walker_key(walker), Thrust { x: 1, y: 1 })
            .unwrap();
    }
    assert_eq!(game.pending_rerun(), Some(20));
    let mut seen = Vec::new();
    game.step_observed(|_, _| {}, |tick, _| seen.push(tick))
        .unwrap();
    assert_eq!(seen, (20..=30).collect::<Vec<_>>());
    assert_eq!(game.rollbacks().count, 1);
    assert_eq!(game.rollbacks().ticks_rerun, 10);
    assert_eq!(game.timing().samples, 31);
}

#[test]
fn an_entity_added_between_ticks_is_added_again_at_the_same_tick() {
    // The newcomer of tick 40 is not in the state of tick 35. A late intent
    // for tick 35 must not lose it, and must not add it before tick 40.
    let intent = Intent {
        tick: 35,
        walker: 9,
        thrust: Thrust { x: -8, y: 8 },
        late: 12,
    };
    let (on_time, _, _) = run(&[intent], |_| 0);
    let (late, _, game) = run(&[intent], |i| i.late);
    assert_eq!(late, on_time);
    assert!(!late[38].keys.contains(&Key(77)));
    assert!(late[40].keys.contains(&Key(77)));
    assert!(game.simulation().contains(Key(77)));
    // Its bullets have keys derived from its own: the same in both runs.
    let bullets = |outcomes: &[Outcome]| outcomes[60].keys.len();
    assert_eq!(bullets(&late), bullets(&on_time));
}

#[test]
fn a_restore_by_hand_starts_a_new_window() {
    let mut game = game_at(30);
    let saved = game.simulation().save();
    game.step().unwrap();
    game.restore(&saved).unwrap();
    assert_eq!(game.next_tick(), 30);
    assert!(game.history().is_empty());
    assert!(game.inputs_at(29).is_err());
    game.inputs_at(30).unwrap();
    game.step().unwrap();
    game.inputs_at(30).unwrap();
    assert_eq!(game.pending_rerun(), Some(30));
}

/// The world is filled again in place: the border copies of the tick the
/// game was in must not show up in the tick it went back to.
#[test]
fn border_copies_are_gone_after_going_back() {
    let seen = Arc::new(AtomicUsize::new(0));
    let count = seen.clone();
    let look = System::new("look")
        .reads::<Thrust>()
        .looks_up::<Thrust>()
        .run_world_with_copies(move |_, copies, _| {
            count.store(copies.entity_count(), Relaxed);
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![look]).unwrap(), 1);
    sim.spawn(Key(1), EntityBuilder::new().with(Thrust { x: 1, y: 0 }))
        .unwrap();
    let mut history = History::new();
    history.record(&sim);
    let copy = EntityRecord {
        key: Key(2),
        components: sim.record(Key(1)).unwrap().components,
    };
    sim.set_ghosts(&[copy]).unwrap();
    sim.tick(&TickInputs::new()).unwrap();
    assert_eq!(seen.load(Relaxed), 1);
    history.rewind(&mut sim, 0).unwrap();
    sim.tick(&TickInputs::new()).unwrap();
    assert_eq!(seen.load(Relaxed), 0);
}
