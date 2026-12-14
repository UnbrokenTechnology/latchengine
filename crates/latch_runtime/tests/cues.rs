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
    c.pickup(player, (0., 0.9, 0.))?;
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
        assert_eq!(c.scene.hud.labels[0].text(), "Score  1");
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
        c.advance(Duration::from_millis(16), |_, _| {})?;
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
            c.advance(Duration::from_millis(16), |_, _| {})?;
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
    let left = c.pickup(player, (-3., 1., 0.))?;
    let right = c.pickup(player, (3., 1., 0.))?;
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
                "Score  1"
            } else {
                "Score  0"
            }
        );
        assert_eq!(log.0.borrow().len(), heard);
    }
    Ok(())
}
