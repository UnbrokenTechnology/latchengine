//! A view that is shown the frames a game publishes holds the game's state:
//! with entities spawned and despawned every tick, frames left out, late
//! intents that run ticks again, and a step back to an older frame.

mod common;

use common::logic_game::*;
use latch_core::scheduler::{Key, Schedule, Simulation, StateFrame, View, ROLLBACK_TICKS};
use latch_core::Game;
use std::collections::BTreeMap;

const WALKERS: usize = 300;

fn game() -> Game {
    let mut sim = Simulation::new(Schedule::build(systems()).unwrap(), 0xC0FFEE);
    for (key, builder) in scene(WALKERS, 6) {
        sim.spawn(key, builder).unwrap();
    }
    Game::from_simulation(sim)
}

fn assert_same(view: &View, hash: u64, keys: &[Key], tick: u64) {
    let state = view.state();
    assert_eq!(state.state_hash(), hash, "tick {tick}");
    assert_eq!(state.tick_number(), tick);
    assert_eq!(state.entity_count(), keys.len());
    assert_eq!(state.keys(), keys);
    // Looked up by key, not only as rows.
    for &key in keys {
        assert!(state.local_entity(key).is_some(), "{key:?} at {tick}");
    }
}

#[test]
fn a_view_holds_the_state_of_every_frame_it_shows() {
    for seed in [1, 7, 2026] {
        let mut next = lcg(seed);
        let mut game = game();
        let mut view = View::new();
        let world = view.state().local_world_id();
        let mut handles = BTreeMap::new();
        let mut kept: Option<(StateFrame, u64, Vec<Key>)> = None;
        let (mut came, mut went) = (0, 0);
        for _ in 0..200 {
            // Now and then an intent for a tick that has run.
            if next(4) == 0 {
                let tick = game.next_tick().saturating_sub(next(ROLLBACK_TICKS + 1));
                if tick >= game.oldest_open_tick() {
                    let thrust = Thrust {
                        x: next(15) as i32 - 7,
                        y: next(15) as i32 - 7,
                    };
                    let key = scene(WALKERS, 6)[next(WALKERS as u64) as usize].0;
                    game.input_at(tick, key, thrust).unwrap();
                }
            }
            game.step().unwrap();
            let frame = game.publish();
            let sim = game.simulation();
            assert_eq!(frame.tick(), game.next_tick());
            assert_eq!(frame.entity_count(), sim.entity_count());
            if next(3) == 0 {
                continue; // this one is lost
            }
            let (hash, keys) = (sim.state_hash(), sim.keys());
            view.show(&frame).unwrap();
            assert_same(&view, hash, &keys, frame.tick());
            // The same key keeps its handle; a gone one does not resolve.
            let now: BTreeMap<_, _> = keys
                .iter()
                .map(|&key| (key, view.state().local_entity(key).unwrap()))
                .collect();
            for (key, entity) in &handles {
                match now.get(key) {
                    Some(same) => assert_eq!(same, entity),
                    None => {
                        went += 1;
                        assert_eq!(view.state().local_entity(*key), None);
                    }
                }
            }
            came += now.keys().filter(|key| !handles.contains_key(key)).count();
            handles = now;
            if next(20) == 0 {
                // An older frame, then the newest again.
                if let Some((old, hash, keys)) = &kept {
                    view.show(old).unwrap();
                    assert_same(&view, *hash, keys, old.tick());
                    view.show(&frame).unwrap();
                    handles = view
                        .state()
                        .keys()
                        .into_iter()
                        .map(|key| (key, view.state().local_entity(key).unwrap()))
                        .collect();
                }
                kept = Some((frame, hash, keys));
            }
        }
        assert!(went > 50 && came > WALKERS + 50, "{came} came, {went} went");
        assert!(game.rollbacks().count > 20);
        // Corrections and steps back are not another world to the scene.
        assert_eq!(view.state().local_world_id(), world);
    }
}

/// Publishing changes nothing in the game and copies nothing twice.
#[test]
fn a_published_state_is_the_one_the_history_keeps() {
    let (mut quiet, mut published) = (game(), game());
    for tick in 0..60 {
        if tick % 9 == 8 {
            for game in [&mut quiet, &mut published] {
                let key = scene(WALKERS, 6)[tick as usize].0;
                game.input_at(tick - 5, key, Thrust { x: 5, y: -5 })
                    .unwrap();
            }
        }
        quiet.step().unwrap();
        published.step().unwrap();
        assert_eq!(
            quiet.simulation().state_hash(),
            published.simulation().state_hash()
        );
        assert_eq!(
            quiet.history().last_record().0,
            published.history().last_record().0,
            "bytes copied for tick {tick}"
        );
        published.publish();
        assert_eq!(quiet.oldest_open_tick(), published.oldest_open_tick());
    }
    assert_eq!(quiet.history().byte_len(), published.history().byte_len());
}
