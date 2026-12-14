use super::*;
use crate::Position;
use std::time::Duration;
use KeyCode::*;

#[test]
fn bindings_edges_focus_and_hotplug() {
    let mut c = Controls::default();
    for (key, action) in [
        (Space, Jump),
        (ArrowUp, Forward),
        (KeyW, Forward),
        (KeyS, Backward),
        (ArrowDown, Backward),
    ] {
        c.key(key, true);
        c.key(key, false);
        let a = c.tick(0.);
        assert_eq!(
            a,
            match action {
                Jump => Locomotion {
                    jump: crate::Jump::TAKE_OFF,
                    ..Default::default()
                },
                Forward => Locomotion::walking(0, -127),
                Backward => Locomotion::walking(0, 127),
                _ => unreachable!(),
            }
        );
        assert_eq!(c.tick(0.), Locomotion::default());
    }
    c.bind_key(Jump, KeyJ);
    c.key(Space, true);
    assert_eq!(c.tick(0.), Locomotion::default());
    c.key(KeyJ, true);
    c.button(0, Button::South, true);
    c.key(KeyJ, false);
    assert_eq!(c.tick(0.).jump, crate::Jump::TAKE_OFF_AND_SUSTAIN);
    assert_eq!(c.tick(0.).jump, crate::Jump::SUSTAIN);
    c.button(1, Button::DPadLeft, true);
    c.disconnect(0);
    let a = c.tick(0.);
    assert_eq!(a.jump, crate::Jump::NONE);
    assert_eq!(a.move_x, -127);
    c.disconnect(1);
    assert_eq!(c.tick(0.).move_x, 0);
    c.bind_button(Jump, Button::East);
    c.button(1, Button::East, true);
    c.key(KeyA, true);
    c.key(ArrowLeft, true);
    c.key(KeyA, false);
    c.stick(2, 0, 1.);
    assert_eq!(c.tick(0.).move_x, 0);
    c.focus(false);
    c.button(1, Button::East, true);
    c.key(ArrowRight, true);
    c.focus(true);
    let a = c.tick(0.);
    assert_eq!(a, Locomotion::default());
    assert_eq!(a.move_x, 0);
    assert_eq!(c.tick(0.), Locomotion::default());
}

#[test]
fn analog_range_and_disconnect() {
    let mut c = Controls::default();
    for (v, x) in [(0.18, 0), (-0.17, 0), (0.59, 64), (-1., -127), (1.2, 127)] {
        c.stick(7, 0, v);
        assert_eq!(c.tick(0.).move_x, x);
    }
    c.disconnect(7);
    assert_eq!(c.tick(0.).move_x, 0);
    c.button(7, Button::DPadRight, true);
    assert_eq!(c.tick(0.).move_x, 127);
}

#[test]
fn next_tick_at_every_millisecond_phase_and_no_repeated_tap() -> crate::Result<()> {
    for ms in 0..16 {
        let (mut room, player) = fixed_speed_fixture(4.5)?;
        room.advance(Duration::from_millis(ms), |_, _| panic!())?;
        room.devices.controls(0).key(KeyD, true);
        room.devices.controls(0).key(KeyD, false);
        room.devices.controls(0).button(1, Button::South, true);
        room.devices.controls(0).button(1, Button::South, false);
        let wait = room.game.time_until_tick();
        assert_eq!(wait, Duration::from_millis(16 - ms));
        room.advance(wait, |id, s| {
            assert_eq!(id, 0);
            let a = s.get::<Locomotion>(player).unwrap();
            assert_eq!(a.jump, crate::Jump::TAKE_OFF);
            assert_eq!(a.move_x, 127);
            assert_eq!(s.get::<Position>(player).unwrap().x, 4000);
        })?;
        assert_eq!(room.game.next_tick(), 1);
        room.advance(Duration::from_millis(64), |_, s| {
            assert_eq!(s.get::<Locomotion>(player).unwrap(), Locomotion::default());
            assert_eq!(s.get::<Position>(player).unwrap().x, 4000);
        })?;
    }
    Ok(())
}

#[test]
fn live_intents_replay_at_every_display_rate() -> crate::Result<()> {
    assert_eq!(std::mem::size_of::<Locomotion>(), 3);
    let (mut room, player) = fixed_speed_fixture(4.5)?;
    let mut records = vec![];
    let mut hashes = vec![];
    for id in 0..1000 {
        match id {
            2 => room.devices.controls(0).key(ArrowRight, true),
            201 => room.devices.controls(0).key(KeyW, true),
            398 => room.devices.controls(0).key(KeyW, false),
            200 => room.devices.controls(0).key(ArrowRight, false),
            203 => room.devices.controls(0).stick(0, 0, -0.63),
            208 => {
                room.devices.controls(0).key(Space, true);
                room.devices.controls(0).key(Space, false);
            }
            400 => room.devices.controls(0).disconnect(0),
            500 => room.devices.controls(0).button(2, Button::DPadLeft, true),
            800 => room.devices.controls(0).focus(false),
            _ => {}
        }
        room.advance(Duration::from_millis(16), |_, s| {
            records.push(s.get::<Locomotion>(player).unwrap());
            hashes.push(s.state_hash());
        })?;
        let pos = room.game.get::<Position>(player).unwrap();
        assert_eq!(pos.y, 0);
        match id {
            0 => assert_eq!(pos.x, 0),
            199 => assert_eq!(pos.x, 568000),
            999 => assert_eq!(pos.x, -568000),
            _ => {}
        }
    }
    for hz in [30u64, 60, 144] {
        let (mut playback, key) = fixed_speed_fixture(4.5)?;
        for (id, &a) in records.iter().enumerate() {
            playback.game.inputs_at(id as u64)?.set(key, a);
        }
        let mut actual = vec![];
        let mut previous = Duration::ZERO;
        for frame in 1..=hz * 16 {
            let now = Duration::from_nanos(frame * 1_000_000_000 / hz);
            playback.scene.camera.orbit(2., 0.15);
            playback.advance(now - previous, |_, s| actual.push(s.state_hash()))?;
            previous = now;
        }
        assert_eq!(actual.len(), 1000);
        for (id, (a, b)) in hashes.iter().zip(actual).enumerate() {
            assert_eq!(*a, b, "{hz} Hz tick {id}");
        }
    }
    Ok(())
}

#[test]
fn camera_relative_input_is_world_space_and_speed_is_bounded() -> crate::Result<()> {
    let (mut room, k) = fixed_speed_fixture(5.)?;
    room.scene.camera.orbit(90., 0.);
    room.devices.controls(0).key(KeyCode::KeyW, true);
    room.advance(std::time::Duration::from_millis(16), |_, _| {})?;
    let a = room.game.get::<Locomotion>(k).unwrap();
    assert_eq!((a.move_x, a.move_z), (-127, 0));
    assert_eq!(a.jump, crate::Jump::NONE);
    room.devices.controls(0).key(KeyCode::KeyD, true);
    room.advance(std::time::Duration::from_millis(16), |_, _| {})?;
    let p = room.game.get::<crate::Position>(k).unwrap();
    let d = (p.x + 4000).pow(2) + p.z.pow(2);
    assert!((3998 * 3998..=4000 * 4000).contains(&d));
    Ok(())
}

#[test]
fn stick_mouse_and_dpad_orbit_and_move() {
    let mut c = Controls::default();
    let mut camera = crate::Camera::default();
    c.stick(0, 2, -1.);
    c.orbit(&mut camera, 90. / 127.);
    assert!((camera.heading() - 90.).abs() < 0.001);
    c.stick(0, 1, 1.);
    assert_eq!(c.tick(camera.heading()).move_x, -127);
    c.disconnect(0);
    c.button(1, Button::DPadDown, true);
    assert_eq!(c.tick(0.).move_z, 127);
    c.drag(true);
    c.mouse(500., 200., &mut camera);
    c.mouse(125., 200., &mut camera);
    assert!((camera.heading() - 180.).abs() < 0.001);
    c.focus(false);
    c.mouse(300., 200., &mut camera);
    assert!((camera.heading() - 180.).abs() < 0.001);
}

// Exact displacement is part of these input timing assertions. Supply an
// instantaneous rule explicitly so acceleration cannot mask a dropped tick.
fn fixed_speed_fixture(height: f64) -> crate::Result<(crate::Client, crate::Key)> {
    use crate::{flat_motor, Client, Game, Key, Scene, Walker};
    use latch_core::scheduler::{Schedule, Simulation};
    let k = Key(1);
    let schedule = Schedule::build(vec![flat_motor(12., 12.)?])?;
    let mut game = Game::from_simulation(Simulation::new(schedule, 0));
    game.spawn(k, Walker::default().at(Position::default()))?;
    let mut client = Client::new(game, Scene::new(12., height, 12.)?);
    client.scene.follow(k);
    client
        .sources
        .possess(k, client.devices.add(Controls::default()));
    Ok((client, k))
}
