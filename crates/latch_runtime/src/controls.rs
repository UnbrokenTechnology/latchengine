//! Only the desktop adapter sees device identities or floating-point axes.
use crate::{Action, Actions, Button, KeyCode};
use gilrs::{Axis, EventType, Gilrs};
use Action::*;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Key(KeyCode),
    Button(usize, Button),
    Stick(usize),
}

pub struct Controls {
    keys: Vec<(KeyCode, Action)>,
    buttons: Vec<(Button, Action)>,
    active: Vec<(Source, Action, i8)>,
    actions: Actions,
    tap: Option<(Source, i8)>,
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
                (KeyW, Jump),
                (ArrowUp, Jump),
            ],
            buttons: vec![
                (Button::DPadLeft, MoveLeft),
                (Button::DPadRight, MoveRight),
                (Button::South, Jump),
            ],
            active: Vec::new(),
            actions: Actions::default(),
            tap: None,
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
            self.tap = Some((
                source,
                if action == MoveLeft {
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

    fn stick(&mut self, id: usize, x: f32) {
        // Remove the central 18% and stretch the remaining travel to full speed.
        // Quantize before rescaling so the exact midpoint rounds to 64.
        let travel = (x.abs().clamp(0., 1.) * 10_000.).round() as i32;
        let strength = ((travel - 1800).max(0) * 127 + 4100) / 8200;
        self.update(
            Source::Stick(id),
            if x < 0. { MoveLeft } else { MoveRight },
            strength as i8,
        );
    }

    fn disconnect(&mut self, id: usize) {
        self.active.retain(
            |(source, _, _)| !matches!(source, Source::Button(i,_)|Source::Stick(i) if *i==id),
        );
        self.refresh();
        if matches!(self.tap,Some((Source::Button(i,_)|Source::Stick(i),_)) if i==id) {
            self.tap = None;
        }
    }

    pub(crate) fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.active.clear();
            self.actions.take_tick();
            self.refresh();
            self.tap = None;
        }
    }

    pub(crate) fn poll(&mut self, pads: &mut Gilrs) {
        while let Some(event) = pads.next_event() {
            let id = event.id.into();
            match event.event {
                EventType::Connected | EventType::Disconnected => self.disconnect(id),
                EventType::ButtonPressed(b, _) => self.button(id, b, true),
                EventType::ButtonReleased(b, _) => self.button(id, b, false),
                EventType::AxisChanged(Axis::LeftStickX, x, _) => self.stick(id, x),
                EventType::AxisChanged(Axis::DPadX, x, _) => {
                    self.button(id, Button::DPadLeft, x < -0.5);
                    self.button(id, Button::DPadRight, x > 0.5);
                }
                _ => {}
            }
        }
        pads.inc();
    }

    pub(crate) fn tick(&mut self) -> Actions {
        let mut actions = self.actions.take_tick();
        if let Some((_, x)) = self.tap.take() {
            if !actions.held(MoveLeft) && !actions.held(MoveRight) {
                actions.move_x = x;
            }
        }
        actions
    }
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
        for key in [Space, ArrowUp, KeyW] {
            c.key(key, true);
            c.key(key, false);
            let a = c.tick();
            assert!(a.pressed(Jump) && a.released(Jump) && !a.held(Jump));
            assert_eq!(c.tick(), Actions::default());
        }
        c.bind_key(Jump, KeyJ);
        c.key(Space, true);
        assert_eq!(c.tick(), Actions::default());
        c.key(KeyJ, true);
        c.button(0, Button::South, true);
        c.key(KeyJ, false);
        assert!(c.tick().held(Jump));
        c.button(1, Button::DPadLeft, true);
        c.disconnect(0);
        let a = c.tick();
        assert!(a.released(Jump));
        assert_eq!(a.move_x, -127);
        c.disconnect(1);
        assert_eq!(c.tick().move_x, 0);
        c.bind_button(Jump, Button::East);
        c.button(1, Button::East, true);
        c.key(KeyA, true);
        c.key(ArrowLeft, true);
        c.key(KeyA, false);
        c.stick(2, 1.);
        assert_eq!(c.tick().move_x, 0);
        c.focus(false);
        c.button(1, Button::East, true);
        c.key(ArrowRight, true);
        c.focus(true);
        let a = c.tick();
        assert!(a.released(MoveLeft) && a.released(MoveRight) && a.released(Jump));
        assert_eq!(a.move_x, 0);
        assert_eq!(c.tick(), Actions::default());
    }

    #[test]
    fn analog_range_and_disconnect() {
        let mut c = Controls::default();
        for (v, x) in [(0.18, 0), (-0.17, 0), (0.59, 64), (-1., -127), (1.2, 127)] {
            c.stick(7, v);
            assert_eq!(c.tick().move_x, x);
        }
        c.disconnect(7);
        assert_eq!(c.tick().move_x, 0);
        c.button(7, Button::DPadRight, true);
        assert_eq!(c.tick().move_x, 127);
    }

    #[test]
    fn next_tick_at_every_millisecond_phase_and_no_repeated_tap() -> crate::Result<()> {
        for ms in 0..16 {
            let mut room = Room::new(12., 4.5)?;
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
        let mut room = Room::new(12., 4.5)?;
        let player = room.walking_player(0)?;
        let mut records = vec![];
        let mut hashes = vec![];
        for id in 0..1000 {
            match id {
                2 => room.controls.key(ArrowRight, true),
                200 => room.controls.key(ArrowRight, false),
                203 => room.controls.stick(0, -0.63),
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
            let mut playback = Room::new(12., 4.5)?;
            let key = playback.walking_player(0)?;
            for (id, &a) in records.iter().enumerate() {
                playback.game.inputs_at(id as u64)?.set(key, a);
            }
            let mut actual = vec![];
            let mut previous = Duration::ZERO;
            for frame in 1..=hz * 16 {
                let now = Duration::from_nanos(frame * 1_000_000_000 / hz);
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
