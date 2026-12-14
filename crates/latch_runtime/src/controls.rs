//! Only the desktop adapter sees device identities or floating-point axes.
use crate::{Action, Actions, Button, KeyCode};
use gilrs::{Axis, EventType, Gilrs};
use Action::*;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Key(KeyCode),
    Button(usize, Button),
    Stick(usize, usize),
}

pub struct Controls {
    keys: Vec<(KeyCode, Action)>,
    buttons: Vec<(Button, Action)>,
    active: Vec<(Source, Action, i8)>,
    actions: Actions,
    tap: [Option<(Source, i8)>; 2],
    pads: std::collections::BTreeMap<usize, [f32; 4]>,
    dragging: bool,
    cursor: Option<(f64, f64)>,
    focused: bool,
}

impl Default for Controls {
    fn default() -> Self {
        use KeyCode::*;
        Self {
            keys: vec![
                (KeyA, MoveLeft),
                (ArrowLeft, MoveLeft),
                (KeyD, MoveRight),
                (ArrowRight, MoveRight),
                (Space, Jump),
                (KeyW, Forward),
                (ArrowUp, Forward),
                (KeyS, Backward),
                (ArrowDown, Backward),
            ],
            buttons: vec![
                (Button::DPadLeft, MoveLeft),
                (Button::DPadRight, MoveRight),
                (Button::South, Jump),
                (Button::DPadUp, Forward),
                (Button::DPadDown, Backward),
            ],
            active: Vec::new(),
            actions: Actions::default(),
            tap: [None; 2],
            pads: Default::default(),
            dragging: false,
            cursor: None,
            focused: true,
        }
    }
}

impl Controls {
    /// Replace the keyboard bindings for this action. Each key has one meaning.
    pub fn bind_key(&mut self, action: Action, key: KeyCode) {
        self.keys.retain(|&(k, a)| k != key && a != action);
        self.keys.push((key, action));
        self.active
            .retain(|(s, a, _)| !matches!(s,Source::Key(k) if *k==key || *a==action));
        self.refresh();
    }

    pub fn bind_button(&mut self, action: Action, button: Button) {
        self.buttons.retain(|&(b, a)| b != button && a != action);
        self.buttons.push((button, action));
        self.active
            .retain(|(s, a, _)| !matches!(s,Source::Button(_,b) if *b==button || *a==action));
        self.refresh();
    }

    fn update(&mut self, source: Source, action: Action, strength: i8) {
        if !self.focused {
            return;
        }
        if strength > 0 && action != Jump && !self.actions.held(action) {
            let axis = usize::from(matches!(action, Forward | Backward));
            self.tap[axis] = Some((
                source,
                if matches!(action, MoveLeft | Forward) {
                    -strength
                } else {
                    strength
                },
            ));
        }
        self.active.retain(|&(s, _, _)| s != source);
        if strength > 0 {
            self.active.push((source, action, strength));
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        let strength = |action| {
            self.active
                .iter()
                .filter(|(_, a, _)| *a == action)
                .map(|t| t.2)
                .max()
                .unwrap_or(0)
        };
        let (left, right) = (strength(MoveLeft), strength(MoveRight));
        self.actions.set(MoveLeft, left > 0);
        self.actions.set(MoveRight, right > 0);
        self.actions.set(Jump, strength(Jump) > 0);
        self.actions.move_x = right - left;
        self.actions.set(Forward, strength(Forward) > 0);
        self.actions.set(Backward, strength(Backward) > 0);
        self.actions.move_z = strength(Backward) - strength(Forward);
    }

    pub(crate) fn key(&mut self, key: KeyCode, down: bool) {
        if let Some(&(_, action)) = self.keys.iter().find(|(k, _)| *k == key) {
            self.update(Source::Key(key), action, if down { 127 } else { 0 });
        }
    }

    fn button(&mut self, id: usize, button: Button, down: bool) {
        if let Some(&(_, action)) = self.buttons.iter().find(|(b, _)| *b == button) {
            self.update(
                Source::Button(id, button),
                action,
                if down { 127 } else { 0 },
            );
        }
    }

    fn stick(&mut self, id: usize, axis: usize, x: f32) {
        if !self.focused {
            return;
        }
        let pad = self.pads.entry(id).or_default();
        pad[axis] = x.clamp(-1., 1.);
        if axis >= 2 {
            return;
        }
        let [x, y] = radial(pad[0], pad[1]);
        self.update(
            Source::Stick(id, 0),
            if x < 0 { MoveLeft } else { MoveRight },
            x.abs(),
        );
        self.update(
            Source::Stick(id, 1),
            if y < 0 { Backward } else { Forward },
            y.abs(),
        );
    }

    fn disconnect(&mut self, id: usize) {
        self.pads.remove(&id);
        let removed =
            |source: Source| matches!(source,Source::Button(i,_)|Source::Stick(i,_) if i==id);
        self.active.retain(|&(s, _, _)| !removed(s));
        for tap in &mut self.tap {
            if tap.is_some_and(|(s, _)| removed(s)) {
                *tap = None;
            }
        }
        self.refresh();
    }

    pub(crate) fn drag(&mut self, down: bool) {
        self.dragging = down && self.focused;
    }
    pub(crate) fn mouse(&mut self, x: f64, y: f64, camera: &mut crate::Camera) {
        if let Some((px, py)) = self.cursor.replace((x, y)) {
            if self.dragging {
                camera.orbit((px - x) as f32 * 0.24, (y - py) as f32 * 0.2);
            }
        }
    }
    pub(crate) fn orbit(&self, camera: &mut crate::Camera, seconds: f32) {
        for pad in self.pads.values() {
            let [x, y] = radial(pad[2], pad[3]);
            camera.orbit(-(x as f32) * seconds, -(y as f32) * seconds * 0.72);
        }
    }

    pub(crate) fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.active.clear();
            self.actions.take_tick();
            self.refresh();
            self.tap = [None; 2];
            self.pads.clear();
            self.dragging = false;
            self.cursor = None;
        }
    }

    pub(crate) fn poll(&mut self, pads: &mut Gilrs) {
        while let Some(event) = pads.next_event() {
            let id = event.id.into();
            match event.event {
                EventType::Connected | EventType::Disconnected => self.disconnect(id),
                EventType::ButtonPressed(b, _) => self.button(id, b, true),
                EventType::ButtonReleased(b, _) => self.button(id, b, false),
                EventType::AxisChanged(Axis::LeftStickX, x, _) => self.stick(id, 0, x),
                EventType::AxisChanged(Axis::LeftStickY, y, _) => self.stick(id, 1, y),
                EventType::AxisChanged(Axis::RightStickX, x, _) => self.stick(id, 2, x),
                EventType::AxisChanged(Axis::RightStickY, y, _) => self.stick(id, 3, y),
                EventType::AxisChanged(Axis::DPadY, y, _) => {
                    self.button(id, Button::DPadUp, y > 0.5);
                    self.button(id, Button::DPadDown, y < -0.5);
                }
                EventType::AxisChanged(Axis::DPadX, x, _) => {
                    self.button(id, Button::DPadLeft, x < -0.5);
                    self.button(id, Button::DPadRight, x > 0.5);
                }
                _ => {}
            }
        }
        pads.inc();
    }

    pub(crate) fn tick(&mut self, yaw: f32) -> Actions {
        let mut a = self.actions.take_tick();
        let mut x = a.move_x;
        let mut z = a.move_z;
        if let Some((_, v)) = self.tap[0].take() {
            if !a.held(MoveLeft) && !a.held(MoveRight) {
                x = v;
            }
        }
        if let Some((_, v)) = self.tap[1].take() {
            if !a.held(Forward) && !a.held(Backward) {
                z = v;
            }
        }
        let (sin, cos) = yaw.to_radians().sin_cos();
        let (x, z) = (x as f32, z as f32);
        let scale = 127. / x.hypot(z).max(127.);
        a.move_x = ((cos * x + sin * z) * scale).round() as i8;
        a.move_z = ((cos * z - sin * x) * scale).round() as i8;
        a
    }
}

fn radial(x: f32, y: f32) -> [i8; 2] {
    let length = x.hypot(y);
    if length <= 0.18 {
        return [0, 0];
    }
    let travel = (length.min(1.) * 10000.).round();
    let strength = ((travel - 1800.) * 127. / 8200.).round();
    [x, y].map(|v| (v / length * strength).round() as i8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Position, Room};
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
            assert!(a.pressed(action) && a.released(action) && !a.held(action));
            assert_eq!(c.tick(0.), Actions::default());
        }
        c.bind_key(Jump, KeyJ);
        c.key(Space, true);
        assert_eq!(c.tick(0.), Actions::default());
        c.key(KeyJ, true);
        c.button(0, Button::South, true);
        c.key(KeyJ, false);
        assert!(c.tick(0.).held(Jump));
        c.button(1, Button::DPadLeft, true);
        c.disconnect(0);
        let a = c.tick(0.);
        assert!(a.released(Jump));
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
        assert!(a.released(MoveLeft) && a.released(MoveRight) && a.released(Jump));
        assert_eq!(a.move_x, 0);
        assert_eq!(c.tick(0.), Actions::default());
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
            let mut room = Room::new(12., 4.5, 12.)?;
            let player = room.walking_player(0)?;
            room.advance(Duration::from_millis(ms), |_, _| panic!())?;
            room.controls.key(KeyD, true);
            room.controls.key(KeyD, false);
            room.controls.button(1, Button::South, true);
            room.controls.button(1, Button::South, false);
            let wait = room.game.time_until_tick();
            assert_eq!(wait, Duration::from_millis(16 - ms));
            room.advance(wait, |id, s| {
                assert_eq!(id, 0);
                let a = s.get::<Actions>(player).unwrap();
                assert!(a.pressed(Jump) && a.released(Jump));
                assert!(a.pressed(MoveRight) && a.released(MoveRight));
                assert_eq!(s.get::<Position>(player).unwrap().x, 4000);
            })?;
            assert_eq!(room.game.next_tick(), 1);
            room.advance(Duration::from_millis(64), |_, s| {
                assert_eq!(s.get::<Actions>(player).unwrap(), Actions::default());
                assert_eq!(s.get::<Position>(player).unwrap().x, 4000);
            })?;
        }
        Ok(())
    }

    #[test]
    fn live_actions_replay_at_every_display_rate() -> crate::Result<()> {
        assert_eq!(std::mem::size_of::<Actions>(), 4);
        let mut room = Room::new(12., 4.5, 12.)?;
        let player = room.walking_player(0)?;
        let mut records = vec![];
        let mut hashes = vec![];
        for id in 0..1000 {
            match id {
                2 => room.controls.key(ArrowRight, true),
                201 => room.controls.key(KeyW, true),
                398 => room.controls.key(KeyW, false),
                200 => room.controls.key(ArrowRight, false),
                203 => room.controls.stick(0, 0, -0.63),
                208 => {
                    room.controls.key(Space, true);
                    room.controls.key(Space, false);
                }
                400 => room.controls.disconnect(0),
                500 => room.controls.button(2, Button::DPadLeft, true),
                800 => room.controls.focus(false),
                _ => {}
            }
            room.advance(Duration::from_millis(16), |_, s| {
                records.push(s.get::<Actions>(player).unwrap());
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
            let mut playback = Room::new(12., 4.5, 12.)?;
            let key = playback.walking_player(0)?;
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
}

#[test]
fn camera_relative_input_is_world_space_and_speed_is_bounded() -> crate::Result<()> {
    let mut room = crate::Room::new(12., 5., 12.)?;
    let k = room.walking_player(0)?;
    room.scene.camera.orbit(90., 0.);
    room.controls.key(KeyCode::KeyW, true);
    room.advance(std::time::Duration::from_millis(16), |_, _| {})?;
    let a = room.game.get::<Actions>(k).unwrap();
    assert_eq!((a.move_x, a.move_z), (-127, 0));
    assert!(!a.pressed(Jump));
    room.controls.key(KeyCode::KeyD, true);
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
