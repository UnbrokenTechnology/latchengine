use latch_runtime::*;
use std::time::Duration;

const HERO: Key = Key(42);
fn world() -> Result<Client> {
    use latch_core::scheduler::{Schedule, Simulation};
    let schedule = Schedule::build(vec![flat_motor(16., 12.)?])?;
    let mut game = latch_core::Game::from_simulation(Simulation::new(schedule, 0));
    game.spawn(HERO, Walker::default().at(Position::default()))?;
    Ok(Client::new(game, Scene::new(16., 6., 12.)?))
}

fn command(tick: u64) -> Locomotion {
    let mut goal = match tick {
        0..=7 => Locomotion::walking(127, 0),
        8..=15 => Locomotion::walking(0, -127),
        _ => Locomotion::default(),
    };
    goal.jump = match tick {
        3 => Jump::TAKE_OFF_AND_SUSTAIN,
        4 => Jump::SUSTAIN,
        11 => Jump::TAKE_OFF,
        _ => Jump::NONE,
    };
    goal
}
fn timeline() -> Timeline<Locomotion> {
    let mut script = Timeline::default();
    for t in 0..16 {
        script.set(t, command(t));
    }
    script
}

#[test]
fn one_actor_five_sources_and_possession() -> Result<()> {
    use KeyCode::*;
    let mut live = world()?;
    let local = live.devices.add(Controls::default());
    live.sources.possess(HERO, local);
    let tape = live.sources.record::<Locomotion>(HERO);
    let remote = Remote::<Locomotion>::default();
    let mut expected = vec![];
    for t in 0..20 {
        match t {
            0 => live.devices.key(KeyD, true),
            3 => live.devices.key(Space, true),
            5 => live.devices.key(Space, false),
            8 => {
                live.devices.key(KeyD, false);
                live.devices.key(KeyW, true);
            }
            11 => {
                live.devices.key(Space, true);
                live.devices.key(Space, false);
            }
            16 => live.devices.key(KeyW, false),
            _ => {}
        }
        live.advance(latch_core::time::TICK_DURATION, |id, state| {
            let goal = state.get::<Locomotion>(HERO).unwrap();
            assert_eq!(goal, command(id));
            expected.push(state.state_hash());
        })?;
    }
    let mut bot = world()?;
    bot.sources.possess(
        HERO,
        ai(|k, state| {
            assert_eq!(k, HERO);
            let p = state.get::<Position>(k).unwrap();
            let t = state.tick_number();
            assert_eq!(p.x, t.min(8) as i32 * 4000);
            command(t)
        }),
    );
    let mut script = world()?;
    script.sources.possess(HERO, timeline());
    let mut network = world()?;
    network.sources.possess(HERO, remote.clone());
    let mut replay = world()?;
    replay.sources.possess(HERO, tape.clone());
    let mut loopback = std::collections::VecDeque::new();
    for t in 0..16 {
        loopback.push_front((t, tape.get(t).unwrap().encode()));
    }
    remote.receive(0, &[0, 0, 0])?;
    for (tick, packet) in loopback {
        remote.receive(tick, &packet)?;
    }
    assert!(remote.receive(0, &[1, 2]).is_err());
    assert!(remote.receive(0, &[0, 0, 4]).is_err());
    for client in [&mut bot, &mut script, &mut network, &mut replay] {
        for &hash in &expected {
            client.sources.step(&mut client.game)?;
            assert_eq!(client.game.simulation().state_hash(), hash);
        }
    }

    let mut mixed = world()?;
    let start = mixed.game.simulation().save();
    let swaps = mixed.sources.record::<Locomotion>(HERO);
    mixed.sources.possess(HERO, timeline());
    mixed
        .sources
        .possess_at(3, HERO, ai(|_, state| command(state.tick_number())));
    mixed.sources.possess_at(9, HERO, timeline());
    let mut actual = Vec::new();
    for _ in 0..5 {
        mixed.advance(Duration::from_millis(64), |_, s| {
            actual.push(s.state_hash())
        })?;
    }
    assert_eq!(actual, expected);
    mixed.game.restore(&start)?;
    mixed.sources = Sources::default();
    mixed.sources.possess(HERO, swaps);
    for hash in expected {
        mixed.sources.step(&mut mixed.game)?;
        assert_eq!(mixed.game.simulation().state_hash(), hash);
    }
    Ok(())
}

#[test]
fn swaps_are_effective_inside_a_frame_and_explicit_inputs_win_once() -> Result<()> {
    let mut client = world()?;
    let right = Locomotion::walking(127, 0);
    let left = Locomotion::walking(-127, 0);
    let idle = Locomotion::default();
    client.sources.possess(HERO, ai(move |_, _| right));
    client.sources.possess_at(1, HERO, ai(move |_, _| idle));
    client.sources.possess_at(1, HERO, ai(move |_, _| left));
    client.game.inputs_at(2)?.set(HERO, right);
    let tape = client.sources.record::<Locomotion>(HERO);
    let mut goals = vec![];
    client.advance(Duration::from_millis(64), |_, state| {
        goals.push(state.get::<Locomotion>(HERO).unwrap())
    })?;
    assert_eq!(goals, [right, left, right, left]);
    client.sources.release::<Locomotion>(HERO);
    client.sources.step(&mut client.game)?;
    assert_eq!(client.game.get::<Locomotion>(HERO), Some(idle));
    let mut playback = world()?;
    playback.sources.possess(HERO, tape);
    for expected in [right, left, right, left, idle] {
        playback.sources.step(&mut playback.game)?;
        assert_eq!(playback.game.get::<Locomotion>(HERO), Some(expected));
    }
    Ok(())
}

#[test]
fn two_seats_have_separate_keys_and_settings() -> Result<()> {
    let mut client = world()?;
    let second = Key(3);
    client
        .game
        .spawn(second, Walker::new(1.25, 0.5)?.at(Position::default()))?;
    let mut a = Controls::keyboard();
    a.bind_key(Binding::MoveRight, KeyCode::KeyD);
    let mut b = Controls::keyboard();
    b.bind_key(Binding::Forward, KeyCode::ArrowUp);
    client.sources.possess(HERO, client.devices.add(a));
    client.sources.possess(second, client.devices.add(b));
    client.devices.key(KeyCode::KeyD, true);
    client.devices.key(KeyCode::ArrowUp, true);
    client.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
    assert_eq!(
        client.game.get::<Position>(HERO),
        Some(Position::metres(0.04, 0., 0.)?)
    );
    assert_eq!(
        client.game.get::<Position>(second),
        Some(Position::metres(0., 0., -0.02)?)
    );
    client.devices.key(KeyCode::KeyD, false);
    client.advance(latch_core::time::TICK_DURATION, |_, _| {})?;
    assert_eq!(client.game.get::<Position>(HERO).unwrap().x, 4000);
    assert_eq!(client.game.get::<Position>(second).unwrap().z, -4000);
    Ok(())
}

#[test]
fn an_unassigned_slot_starts_neutral_and_clears_one_shot_overrides() -> Result<()> {
    let mut client = world()?;
    let tape = client.sources.record::<Locomotion>(HERO);
    let right = Locomotion::walking(127, 0);
    client.game.inputs_at(1)?.set(HERO, right);
    client.advance(Duration::from_millis(48), |_, _| {})?;
    assert_eq!(tape.get(0), Some(Locomotion::default()));
    assert_eq!(tape.get(1), Some(right));
    assert_eq!(tape.get(2), Some(Locomotion::default()));
    assert_eq!(client.game.get::<Position>(HERO).unwrap().x, 4000);
    Ok(())
}

fn player_in_reused_slot() -> Result<Client> {
    use latch_core::scheduler::{Schedule, Simulation, System};
    let death = System::new("enemy dies").reads::<Position>().each(|rows| {
        if rows.info().tick == 0 {
            rows.despawn(0)?;
        }
        Ok(())
    });
    let schedule = Schedule::build(vec![flat_motor(16., 12.)?, death])?;
    let mut game = Game::from_simulation(Simulation::new(schedule, 0));
    game.spawn(Key(1), Walker::default().at(Position::default()))?;
    game.step()?;
    game.spawn(HERO, Walker::default().at(Position::default()))?;
    Ok(Client::new(game, Scene::new(16., 6., 12.)?))
}

#[test]
fn bare_restore_keeps_renumbered_local_player() -> Result<()> {
    let mut client = player_in_reused_slot()?;
    client
        .sources
        .possess(HERO, client.devices.add(Controls::default()));
    let tick = latch_core::time::TICK_DURATION;
    client.advance(tick, |_, _| {})?;
    let before = client.game.simulation().local_entity(HERO).unwrap();
    let saved = client.game.simulation().save();
    client.advance(tick, |_, _| {})?;
    client.game.restore(&saved)?;
    let after = client.game.simulation().local_entity(HERO).unwrap();
    assert_ne!(before, after);
    client.devices.key(KeyCode::KeyD, true);
    client.advance(tick, |_, _| {})?;
    assert_eq!(
        client.game.get::<Position>(HERO).unwrap().x,
        4000,
        "controls must survive {before:?} becoming {after:?}"
    );
    Ok(())
}

#[test]
fn bare_restore_keeps_ai_recorder_and_pending_change() -> Result<()> {
    let mut c = player_in_reused_slot()?;
    c.sources.possess(
        HERO,
        ai(|k, s| {
            let p = s.get::<Position>(k).unwrap();
            Locomotion::walking(if p.x == 0 { 127 } else { -127 }, 0)
        }),
    );
    let tape = c.sources.record::<Locomotion>(HERO);
    c.sources
        .possess_at(3, HERO, ai(|_, _| Locomotion::walking(0, 127)));
    c.sources.step(&mut c.game)?;
    let saved = c.game.simulation().save();
    c.sources.step(&mut c.game)?;
    let expected = c.game.simulation().state_hash();
    c.game.restore(&saved)?;
    c.sources.step(&mut c.game)?;
    assert_eq!(c.game.simulation().state_hash(), expected);
    c.sources.step(&mut c.game)?;
    assert_eq!(tape.get(3), Some(Locomotion::walking(0, 127)));
    assert_eq!(c.game.get::<Position>(HERO).unwrap().z, 4000);
    Ok(())
}

#[test]
fn assignments_immediately_after_bare_restore_drive_the_restored_actor() -> Result<()> {
    let mut c = player_in_reused_slot()?;
    c.sources
        .possess(HERO, ai(|_, _| Locomotion::walking(127, 0)));
    c.sources.step(&mut c.game)?;
    let saved = c.game.simulation().save();
    c.game.restore(&saved)?;
    let left = Locomotion::walking(-127, 0);
    let forward = Locomotion::walking(0, -127);
    c.sources.possess(HERO, ai(move |_, _| left));
    c.sources.possess_at(3, HERO, ai(move |_, _| forward));
    let tape = c.sources.record::<Locomotion>(HERO);
    c.sources.step(&mut c.game)?;
    c.sources.step(&mut c.game)?;
    assert_eq!(tape.get(2), Some(left));
    assert_eq!(tape.get(3), Some(forward));
    assert_eq!(
        c.game.get::<Position>(HERO),
        Some(Position::metres(0., 0., -0.04)?)
    );
    Ok(())
}
