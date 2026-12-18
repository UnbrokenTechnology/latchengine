use latch_core::scheduler::{Schedule, Simulation, System};
use latch_runtime::*;
use std::{cell::RefCell, rc::Rc, time::Duration};

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<Play>>>);
impl Output for Log {
    fn play(&mut self, sound: Play) -> bool {
        self.0.borrow_mut().push(sound);
        true
    }
}

#[test]
fn score_rewinds_and_sounds_do_not_repeat() -> Result<()> {
    let mut room = Room::new(10., 8., 8.)?;
    room.platform((0., -0.25, 0.), (10., 0.5, 8.), 0x69db84)?;
    let player = room.walking_player(0xffad26)?;
    let mut c = room.client;
    c.show_score(player);
    c.pickup((0., 0.9, 0.))?;
    let mut script = Timeline::default();
    for tick in 1..30 {
        script.set(
            tick,
            Locomotion {
                jump: if tick == 1 {
                    Jump::TAKE_OFF_AND_SUSTAIN
                } else {
                    Jump::SUSTAIN
                },
                ..Default::default()
            },
        );
    }
    c.sources.possess(player, script);
    let log = Log::default();
    c.cues.output(log.clone());
    let checkpoint = c.sources.save(&c.game);
    let mut reference = vec![];
    for pass in 0..4 {
        if pass > 0 {
            c.sources.restore(&mut c.game, &checkpoint)?;
        }
        assert_eq!(c.game.simulation().score(player), 0);
        assert!(c.game.simulation().events().is_empty());
        let mut events = vec![];
        for _ in 0..16 {
            c.advance(Duration::from_millis(64), |_, s| {
                assert_eq!(s.score(player), 1);
                events.push((
                    s.state_hash(),
                    s.events().iter().map(|e| e.id).collect::<Vec<_>>(),
                ));
            })?;
        }
        assert_eq!(
            c.scene.hud.labels[0].text(),
            format!("Player {}  1", player.0)
        );
        if pass == 0 {
            reference = events;
        } else {
            assert_eq!(events, reference);
        }
        assert_eq!(
            log.0.borrow().iter().map(|e| e.tone).collect::<Vec<_>>(),
            [Tone::PICKUP, Tone::JUMP, Tone::LAND]
        );
    }
    Ok(())
}

#[test]
fn fall_return_and_replaced_cues() -> Result<()> {
    let mut room = Room::new(10., 8., 8.)?;
    let k = room.controlled_player_at(
        Position::default(),
        CharacterSettings {
            return_below: Some(-1.),
            ..Default::default()
        },
    )?;
    let mut c = room.client;
    let log = Log::default();
    c.cues.output(log.clone());
    c.cues.silence::<Returned>();
    c.cues.on::<FellOut>(|e| {
        assert!(e.from.y < -100000);
        Cue::pickup()
    });
    for _ in 0..30 {
        c.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
        let events = c.game.simulation().events();
        if !events.is_empty() {
            assert_eq!(events.len(), 2);
            assert!(events[0].get::<FellOut>().is_some());
            assert!(events[1].get::<Returned>().is_some());
            assert!(c.game.get::<Position>(k).unwrap().y > -100000);
            assert_eq!(log.0.borrow().len(), 1);
            assert_eq!(log.0.borrow()[0].tone, Tone::PICKUP);
            return Ok(());
        }
    }
    panic!("no return event")
}

#[derive(Clone, Copy)]
struct Hit(u8);
impl Event for Hit {
    const KIND: &'static str = "test.hit";
}

#[test]
fn worker_count_does_not_change_occurrences() {
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let hits = |name, base| {
                    System::new(name).reads::<Position>().each(move |rows| {
                        for i in 0..rows.len() {
                            rows.emit(i, Hit(base))?;
                            rows.emit(i, Hit(base + 1))?;
                        }
                        Ok(())
                    })
                };
                let schedule = Schedule::build(vec![hits("first", 0), hits("second", 2)]).unwrap();
                let mut game = Game::from_simulation(Simulation::new(schedule, 0));
                for i in (0..10000).rev() {
                    game.spawn_mover(Key(i), Velocity::default()).unwrap();
                }
                game.step().unwrap();
                game.simulation()
                    .events()
                    .iter()
                    .map(|e| (e.id, e.get::<Hit>().unwrap().0))
                    .collect::<Vec<_>>()
            })
    };
    let events = run(1);
    assert_eq!(events, run(4));
    assert_eq!(events.len(), 40000);
    for (i, (id, value)) in events.into_iter().enumerate() {
        assert_eq!(id.entity, Key(i as u64 / 4));
        assert_eq!(id.occurrence, (i % 4) as u32);
        assert_eq!(value, (i % 4) as u8);
    }
}

#[test]
fn hard_landings_are_louder_than_small_drops() -> Result<()> {
    let drop_from = |y| -> Result<(f32, f32)> {
        let mut room = Room::new(10., 8., 8.)?;
        room.platform((0., -0.25, 0.), (10., 0.5, 8.), 0x69db84)?;
        room.controlled_player_at(Position::metres(0., y, 0.)?, CharacterSettings::default())?;
        let log = Log::default();
        let c = &mut room.client;
        c.cues.output(log.clone());
        for _ in 0..70 {
            c.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
            if let Some(hit) = c
                .game
                .simulation()
                .events()
                .iter()
                .find_map(|e| e.get::<Landed>())
            {
                let plays = log.0.borrow();
                assert_eq!(plays.len(), 1);
                assert_eq!(plays[0].tone, Tone::LAND);
                return Ok((hit.metres_per_second(), plays[0].gains[0]));
            }
        }
        panic!("missing landing")
    };
    let small = drop_from(1.1)?;
    let large = drop_from(2.5)?;
    assert!(small.0 > 0. && small.0 < large.0 && small.1 > 0. && small.1 < large.1);
    Ok(())
}

#[test]
fn corrections_update_the_score_and_only_new_cues_play() -> Result<()> {
    let mut room = Room::new(10., 8., 8.)?;
    let player = room.walking_player(0xffad26)?;
    let mut c = room.client;
    c.show_score(player);
    let left = c.pickup((-3., 1., 0.))?;
    let right = c.pickup((3., 1., 0.))?;
    let log = Log::default();
    c.cues.output(log.clone());
    let save = c.game.simulation().save();
    for (item, heard) in [
        (Some(left), 1),
        (None, 1),
        (Some(right), 2),
        (Some(left), 2),
    ] {
        c.game.restore(&save)?;
        if let Some(key) = item {
            c.game.input(key, Position::metres(0., 1., 0.)?);
        }
        c.advance(Duration::from_millis(64), |_, _| {})?;
        assert_eq!(
            c.scene.hud.labels[0].text(),
            if item.is_some() {
                format!("Player {}  1", player.0)
            } else {
                format!("Player {}  0", player.0)
            }
        );
        assert_eq!(log.0.borrow().len(), heard);
    }
    Ok(())
}

#[test]
fn nearest_collector_then_key_survives_restore_and_removal() {
    let run = |threads, reverse| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(move || {
                let mut game = Game::new();
                let actor = |x| {
                    CharacterSettings::default()
                        .at(Position::metres(x, 0., 0.).unwrap())
                        .unwrap()
                };
                let mut players = [(Key(0), -0.5), (Key(8), 0.5)];
                if reverse {
                    players.reverse();
                }
                for (key, x) in players {
                    game.spawn(key, actor(x).with(Score::default())).unwrap();
                }
                // A closer ordinary AI has no Score, so cannot take either item.
                game.spawn(Key(1), actor(0.)).unwrap();
                for (id, x, points) in [(20, 0., 2), (21, 0.2, 5), (22, 0.4, 1)] {
                    game.spawn(
                        Key(id),
                        Pickup { points }.at(Position::metres(x, 0., 0.).unwrap()),
                    )
                    .unwrap();
                }
                let start = game.simulation().save();
                let mut hashes = vec![];
                for _ in 0..2 {
                    game.step().unwrap();
                    let state = game.simulation();
                    assert_eq!(state.entity_count(), 3);
                    assert_eq!((state.score(Key(0)), state.score(Key(8))), (2, 6));
                    assert_eq!(
                        state
                            .events()
                            .iter()
                            .map(|event| event.get::<Collected>().unwrap().collector)
                            .collect::<Vec<_>>(),
                        [Key(0), Key(8), Key(8)]
                    );
                    hashes.push(state.state_hash());
                    let after = state.save();
                    game.restore(&after).unwrap();
                    game.step().unwrap();
                    assert_eq!(game.simulation().score(Key(8)), 6);
                    assert!(game.simulation().events().is_empty());
                    game.restore(&start).unwrap();
                }
                assert_eq!(hashes[0], hashes[1]);
                hashes
            })
    };
    assert_eq!(run(1, false), run(4, true));
}

#[test]
fn games_can_award_points_from_a_row_rule() -> Result<()> {
    let finish = System::new("finish").writes::<Score>().each(|rows| {
        for score in rows.write::<Score>()? {
            score.add(15);
        }
        Ok(())
    });
    let mut game = Game::from_simulation(Simulation::new(Schedule::build(vec![finish])?, 0));
    game.spawn(
        Key(1),
        latch_core::ecs::EntityBuilder::new().with(Score::default()),
    )?;
    game.step()?;
    assert_eq!(game.simulation().score(Key(1)), 15);
    Ok(())
}

#[test]
fn other_players_are_heard_but_only_personal_and_broadcast_text_is_shown() -> Result<()> {
    let mut room = Room::new(20., 8., 10.)?;
    let first = room.controlled_player()?;
    let other =
        room.controlled_player_at(Position::metres(3., 0.9, 0.)?, CharacterSettings::default())?;
    let client = &mut room.client;
    let log = Log::default();
    client.cues.output(log.clone());
    client.show_score(first);
    client.show_score(other);
    client.pickup_worth((3., 0.9, 0.), 5)?;
    client.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
    assert_eq!(client.scene.hud.notice(), None);
    assert_eq!(client.scene.hud.labels[1].text(), "Player 2  5");
    let gains = log.0.borrow()[0].gains;
    assert!(gains[1] > gains[0]);
    client.pickup_worth((0., 0.9, 0.), 5)?;
    client.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
    assert_eq!(client.scene.hud.notice(), Some("+5"));
    client.cues.on::<Collected>(|pickup| {
        Cue::pickup()
            .message(format!("Won {}", pickup.points))
            .tell_everybody()
    });
    client.pickup_worth((3., 0.9, 0.), 2)?;
    client.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
    assert_eq!(client.scene.hud.notice(), Some("Won 2"));
    Ok(())
}

#[test]
fn view_contacts_use_the_same_rules_and_never_mutate_state() -> Result<()> {
    let mut room = Room::new(20., 8., 10.)?;
    let local = room.controlled_player()?;
    let other = room.controlled_player()?;
    let client = &mut room.client;
    let log = Log::default();
    client.cues.output(log.clone());
    client.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
    let state = client.game.simulation();
    let hash = state.state_hash();
    client
        .cues
        .local(state, &mut client.scene, other, 0, Returned);
    assert_eq!(client.scene.hud.notice(), None);
    client
        .cues
        .on::<Hit>(|hit| Cue::sound(Tone::LAND).message(format!("Step {}", hit.0)));
    for _ in 0..2 {
        client
            .cues
            .local(state, &mut client.scene, local, 0, Hit(3));
    }
    assert_eq!(client.scene.hud.notice(), Some("Step 3"));
    assert_eq!(log.0.borrow().len(), 2);
    assert_eq!(state.state_hash(), hash);
    assert!(state.events().is_empty());
    Ok(())
}

#[test]
fn rollback_beyond_lateness_window_is_quiet_but_old_save_and_restart_are_fresh() -> Result<()> {
    let mut room = Room::new(10., 8., 8.)?;
    room.controlled_player()?;
    let client = &mut room.client;
    client.pickup((0., 0.9, 0.))?;
    let log = Log::default();
    client.cues.output(log.clone());
    let start = client.game.simulation().save();
    let replay = |client: &mut Client, frames| -> Result<()> {
        for _ in 0..frames {
            client.advance(Duration::from_millis(64), |_, _| {})?;
        }
        Ok(())
    };
    replay(client, 16)?;
    client.game.restore(&start)?;
    replay(client, 16)?;
    assert_eq!(log.0.borrow().len(), 1);
    replay(client, 32)?;
    client.game.restore(&start)?;
    replay(client, 1)?;
    assert_eq!(log.0.borrow().len(), 2);
    client.game.restore(&start)?;
    client.cues.restart();
    replay(client, 1)?;
    assert_eq!(log.0.borrow().len(), 3);
    Ok(())
}

#[test]
fn awards_travel_with_the_actor_to_a_new_level() -> Result<()> {
    use latch_core::{ecs::EntityBuilder, feedback::pickups, scheduler::TickInputs};
    let level = || Simulation::new(Schedule::build(vec![pickups()]).unwrap(), 0);
    let mut first = level();
    let player = Key(99);
    first.spawn(
        player,
        EntityBuilder::new()
            .with(Position::default())
            .with(Score::default()),
    )?;
    // Right on the sphere, one unit outside it, and inside its bounding
    // box but outside the sphere. Include depth in the decision.
    for (index, z) in [90_000, 90_001, 80_000].into_iter().enumerate() {
        let position = Position {
            x: if index == 2 { 80_000 } else { 0 },
            y: 0,
            z,
        };
        first.spawn(Key(index as u64), Pickup { points: 5 }.at(position))?;
    }
    first.tick(&TickInputs::new())?;
    assert_eq!(first.score(player), 5);
    assert_eq!(first.entity_count(), 3);
    let mut next = level();
    next.insert(&first.take(player)?)?;
    assert_eq!(next.entity_count(), 1);
    assert_eq!(next.score(player), 5);
    next.tick(&TickInputs::new())?;
    assert_eq!(next.score(player), 5);
    Ok(())
}

#[test]
fn walking_sounds_are_local_replaceable_and_quiet_during_rollback() -> Result<()> {
    let mut room = Room::new(60., 10., 20.)?;
    room.platform((0., -0.25, 0.), (60., 0.5, 20.), 0x55dd66)?;
    let player = room.walking_player(0xffad26)?;
    let client = &mut room.client;
    let log = Log::default();
    client.cues.output(log.clone());
    client.sources.possess(
        player,
        ai(|_, state| {
            let mut goal = Locomotion::walking(60, 0);
            goal.jump = match state.tick_number() {
                40 => Jump::TAKE_OFF_AND_SUSTAIN,
                41..=65 => Jump::SUSTAIN,
                _ => Jump::NONE,
            };
            goal
        }),
    );
    let start = client.sources.save(&client.game);
    let run = |client: &mut Client, ticks| -> Result<Vec<u64>> {
        let mut hashes = Vec::new();
        for _ in 0..ticks {
            let before = log.0.borrow().len();
            client.advance(latch_core::time::TICK_DURATION, |_, state| {
                hashes.push(state.state_hash());
                assert!(state
                    .events()
                    .iter()
                    .all(|event| event.get::<Footfall>().is_none()));
                if state
                    .events()
                    .iter()
                    .any(|event| event.get::<Landed>().is_some())
                {
                    let sounds = log.0.borrow();
                    assert_eq!(
                        sounds[before..]
                            .iter()
                            .filter(|play| play.priority == Priority::Detail)
                            .count(),
                        0
                    );
                }
            })?;
        }
        Ok(hashes)
    };
    let reference = run(client, 150)?;
    let sounds = log.0.borrow().clone();
    assert_eq!(
        sounds.iter().filter(|play| play.tone == Tone::LAND).count(),
        1
    );
    let steps: Vec<_> = sounds
        .iter()
        .filter(|play| play.priority == Priority::Detail)
        .collect();
    assert!(steps.len() > 2);
    assert!(steps.windows(2).any(|pair| pair[0].tone != pair[1].tone));
    assert!(steps
        .iter()
        .all(|play| play.tone.milliseconds <= 70 && play.gains[0] < 0.15));
    client.sources.restore(&mut client.game, &start)?;
    assert_eq!(run(client, 150)?, reference);
    assert_eq!(log.0.borrow().len(), sounds.len());
    run(client, 100)?;
    client.sources.restore(&mut client.game, &start)?;
    log.0.borrow_mut().clear();
    let custom = Tone::new(333, 111, 60);
    client.cues.on::<Footfall>(move |_| Cue::sound(custom));
    assert_eq!(run(client, 150)?, reference);
    assert!(log.0.borrow().iter().any(|play| play.tone == custom));
    client.cues.silence::<Footfall>();
    client.cues.restart();
    client.sources.restore(&mut client.game, &start)?;
    log.0.borrow_mut().clear();
    assert_eq!(run(client, 150)?, reference);
    assert_eq!(
        log.0
            .borrow()
            .iter()
            .map(|play| play.tone)
            .collect::<Vec<_>>(),
        [Tone::JUMP, Tone::LAND]
    );
    Ok(())
}

#[test]
fn nearby_steps_are_panned_and_distant_steps_are_silent() -> Result<()> {
    let mut room = Room::new(60., 12., 50.)?;
    room.platform((0., -0.25, 0.), (60., 0.5, 50.), 0x55dd66)?;
    room.walking_player(0xffad26)?;
    let client = &mut room.client;
    let log = Log::default();
    client.cues.output(log.clone());
    for (actor, x, z) in [(Key(20), 2., 0.), (Key(21), -2., -10.)] {
        client
            .game
            .spawn_character(actor, Position::metres(x, 0.9, z)?)?;
        client.scene.walker(actor, 0.91, 0x334455)?;
        client
            .sources
            .possess(actor, ai(|_, _| Locomotion::walking(0, -60)));
    }
    client.cues.on::<Footfall>(|step| {
        assert_eq!(step.actor, Key(20));
        Cue::sound(Tone::new(218, 72, 58))
    });
    for _ in 0..30 {
        client.advance(Duration::from_millis(64), |_, _| {})?;
    }
    let sounds = log.0.borrow();
    assert!(sounds.len() >= 2);
    assert!(sounds.iter().all(|play| play.gains[1] > play.gains[0]));
    Ok(())
}
