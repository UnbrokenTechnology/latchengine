use latch_core::{
    character::{controller, JumpState},
    scheduler::{Schedule, Simulation, System},
};
use latch_runtime::*;
use std::time::Duration;

fn starter() -> Result<(Client, Key)> {
    let mut room = Room::new(10., 8., 8.)?;
    room.platform((0., -0.25, 0.), (10., 0.5, 8.), 0x69db84)?;
    let player = room.walking_player(0xffad26)?;
    Ok((room.client, player))
}
fn frame(c: &mut Client) -> Result<()> {
    c.advance(Duration::from_millis(16), |_, _| {})
}
fn goal(jump: Jump) -> Locomotion {
    Locomotion {
        jump,
        ..Default::default()
    }
}

#[test]
fn focus_loss_cuts_ascent_and_a_swap_preserves_the_jump() -> Result<()> {
    let (mut local, k) = starter()?;
    let (mut swap, _) = starter()?;
    for c in [&mut local, &mut swap] {
        frame(c)?;
        c.devices.key(KeyCode::Space, true);
        frame(c)?;
        assert!(c.game.get::<Velocity>(k).unwrap().y > 0);
    }
    local.devices.focus(false);
    swap.sources.possess(k, ai(|_, _| goal(Jump::SUSTAIN)));
    for _ in 0..10 {
        frame(&mut local)?;
        frame(&mut swap)?;
    }
    assert_eq!(local.game.get::<Locomotion>(k).unwrap().jump, Jump::NONE);
    assert!(local.game.get::<Position>(k).unwrap().y < swap.game.get::<Position>(k).unwrap().y);
    for _ in 0..65 {
        frame(&mut local)?;
        frame(&mut swap)?;
    }
    for c in [local, swap] {
        assert!(c.game.ground(k).is_some());
    }
    Ok(())
}

#[test]
fn restore_pending_buffer_and_replay_through_remote_and_recording() -> Result<()> {
    let (mut c, k) = starter()?;
    let tape = c.sources.record::<Locomotion>(k);
    let mut script = Timeline::default();
    for t in 1..80 {
        script.set(
            t,
            goal(if t == 1 || t == 47 {
                Jump::TAKE_OFF_AND_SUSTAIN
            } else {
                Jump::SUSTAIN
            }),
        );
    }
    c.sources.possess(k, script);
    let mut hashes = vec![];
    for _ in 0..48 {
        frame(&mut c)?;
        hashes.push(c.game.simulation().state_hash());
    }
    assert!(c.game.ground(k).is_none());
    assert_eq!(c.game.get::<JumpState>(k).unwrap().buffer_left, 8);
    let checkpoint = c.sources.save(&c.game);
    for _ in 48..110 {
        frame(&mut c)?;
        hashes.push(c.game.simulation().state_hash());
    }
    c.sources.restore(&mut c.game, &checkpoint)?;
    for (t, h) in hashes.iter().enumerate().skip(48) {
        frame(&mut c)?;
        assert_eq!(c.game.simulation().state_hash(), *h, "restore tick {t}");
        if t == 52 {
            assert!(c.game.get::<Velocity>(k).unwrap().y > 0);
        }
    }
    let (mut recording, _) = starter()?;
    let (mut network, _) = starter()?;
    let remote = Remote::<Locomotion>::default();
    recording.sources.possess(k, tape.snapshot());
    network.sources.possess(k, remote.clone());
    for (t, h) in hashes.into_iter().enumerate() {
        remote.receive(t as u64, &tape.get(t as u64).unwrap().encode())?;
        for view in [&mut recording, &mut network] {
            frame(view)?;
            assert_eq!(view.game.simulation().state_hash(), h, "tick {t}");
        }
    }
    Ok(())
}

#[test]
fn death_in_flight_discards_jump_and_brain() -> Result<()> {
    let die = System::new("despawn").reads::<JumpState>().each(|rows| {
        if rows.info().tick == 6 {
            rows.despawn(0)?;
        }
        Ok(())
    });
    let mut game = Game::from_simulation(Simulation::new(
        Schedule::build(vec![controller(), latch_core::level::movement(), die])?,
        0,
    ));
    let k = Key(1);
    let centre = Position::metres(0., 0.9, 0.)?;
    game.spawn_box(Key(0), LevelBox::metres([0., -0.1, 0.], [8., 0.2, 8.])?)?;
    game.spawn_character(k, centre)?;
    let mut sources = Sources::default();
    sources.possess(
        k,
        ai(|k, s| {
            s.get::<Position>(k).unwrap();
            goal(match s.tick_number() {
                1 | 5 => Jump::TAKE_OFF_AND_SUSTAIN,
                _ => Jump::SUSTAIN,
            })
        }),
    );
    for _ in 0..6 {
        sources.step(&mut game)?;
    }
    assert!(game.get::<Position>(k).unwrap().y > centre.y);
    assert!(game.get::<JumpState>(k).unwrap().buffer_left > 0);
    sources.step(&mut game)?;
    assert!(!game.simulation().contains(k));
    game.spawn_character(k, centre)?;
    for _ in 0..4 {
        sources.step(&mut game)?;
    }
    assert_eq!(sources.slot_count(), 0);
    assert_eq!(game.get::<Position>(k), Some(centre));
    assert_eq!(game.get::<JumpState>(k).unwrap().buffer_left, 0);
    Ok(())
}

#[test]
fn restored_ai_and_remote_release_only_their_own_jump() -> Result<()> {
    let (mut bot, k) = starter()?;
    let (mut peer, _) = starter()?;
    let remote = Remote::<Locomotion>::default();
    peer.sources.possess(k, remote.clone());
    fn intent(t: u64) -> Locomotion {
        goal(match t {
            1 => Jump::TAKE_OFF_AND_SUSTAIN,
            2..=4 => Jump::SUSTAIN,
            _ => Jump::NONE,
        })
    }
    bot.sources.possess(k, ai(|_, s| intent(s.tick_number())));
    for t in 0..5 {
        remote.receive(t, &intent(t).encode())?;
        frame(&mut bot)?;
        frame(&mut peer)?;
    }
    let saved = bot.game.simulation().save();
    for boost in [false, true] {
        for c in [&mut bot, &mut peer] {
            c.game.restore(&saved)?;
            if boost {
                c.game.input(k, Velocity::new(0, 24024, 0));
            }
        }
        for t in 5..10 {
            remote.receive(t, &intent(t).encode())?;
            frame(&mut bot)?;
            frame(&mut peer)?;
            assert_eq!(
                bot.game.simulation().state_hash(),
                peer.game.simulation().state_hash()
            );
            if t == 5 {
                assert_eq!(
                    bot.game.get::<Velocity>(k).unwrap().y,
                    if boost { 23562 } else { 5544 }
                );
            }
        }
    }
    Ok(())
}
