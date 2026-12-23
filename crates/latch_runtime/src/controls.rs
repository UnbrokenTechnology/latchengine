//! Only the desktop adapter sees device identities or floating-point axes.
use crate::{Button, KeyCode, Locomotion};
/// Physical bindings for the default walker. Game verbs can bind directly on Devices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Binding {
    MoveLeft,
    MoveRight,
    Forward,
    Backward,
    Jump,
}

use gilrs::{Axis, EventType};
use Binding::*;

#[derive(Clone, Copy, PartialEq)]
enum DeviceInput {
    Key(KeyCode),
    Button(usize, Button),
    Stick(usize, usize),
}

type Active = Vec<(DeviceInput, Binding, i8)>;

pub struct Controls {
    keys: Vec<(KeyCode, Binding)>,
    buttons: Vec<(Button, Binding)>,
    active: Active,
    /// What was active at the last sample.
    sampled: Active,
    jump_requested: bool,
    pub(crate) gamepads: bool,
    tap: [Option<(DeviceInput, i8)>; 2],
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
            sampled: Vec::new(),
            jump_requested: false,
            gamepads: true,
            tap: [None; 2],
            pads: Default::default(),
            dragging: false,
            cursor: None,
            focused: true,
        }
    }
}

impl Controls {
    /// Start a second keyboard layout without inherited keys or shared pads.
    pub fn keyboard() -> Self {
        Self {
            keys: Vec::new(),
            buttons: Vec::new(),
            gamepads: false,
            ..Self::default()
        }
    }
    fn strength(&self, action: Binding) -> i8 {
        strength(&self.active, action)
    }
    /// Replace the keyboard bindings for this action. Each key has one meaning.
    pub fn bind_key(&mut self, action: Binding, key: KeyCode) {
        self.keys.retain(|&(k, a)| k != key && a != action);
        self.keys.push((key, action));
        self.active
            .retain(|(s, a, _)| !matches!(s,DeviceInput::Key(k) if *k==key || *a==action));
    }

    pub fn bind_button(&mut self, action: Binding, button: Button) {
        self.buttons.retain(|&(b, a)| b != button && a != action);
        self.buttons.push((button, action));
        self.active
            .retain(|(s, a, _)| !matches!(s,DeviceInput::Button(_,b) if *b==button || *a==action));
    }

    fn update(&mut self, source: DeviceInput, action: Binding, strength: i8) {
        if !self.focused {
            return;
        }
        if strength > 0 && action == Jump && self.strength(Jump) == 0 {
            self.jump_requested = true;
        }
        if strength > 0 && action != Jump && self.strength(action) == 0 {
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
    }

    pub(crate) fn key(&mut self, key: KeyCode, down: bool) {
        if let Some(&(_, action)) = self.keys.iter().find(|(k, _)| *k == key) {
            self.update(DeviceInput::Key(key), action, if down { 127 } else { 0 });
        }
    }

    pub(crate) fn button(&mut self, id: usize, button: Button, down: bool) {
        if let Some(&(_, action)) = self.buttons.iter().find(|(b, _)| *b == button) {
            self.update(
                DeviceInput::Button(id, button),
                action,
                if down { 127 } else { 0 },
            );
        }
    }

    pub(crate) fn stick(&mut self, id: usize, axis: usize, x: f32) {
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
            DeviceInput::Stick(id, 0),
            if x < 0 { MoveLeft } else { MoveRight },
            x.abs(),
        );
        self.update(
            DeviceInput::Stick(id, 1),
            if y < 0 { Backward } else { Forward },
            y.abs(),
        );
    }

    pub(crate) fn disconnect(&mut self, id: usize) {
        self.pads.remove(&id);
        let removed = |source: DeviceInput| matches!(source,DeviceInput::Button(i,_)|DeviceInput::Stick(i,_) if i==id);
        self.active.retain(|&(s, _, _)| !removed(s));
        for tap in &mut self.tap {
            if tap.is_some_and(|(s, _)| removed(s)) {
                *tap = None;
            }
        }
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
            self.jump_requested = false;
            self.tap = [None; 2];
            self.pads.clear();
            self.dragging = false;
            self.cursor = None;
        }
    }

    pub(crate) fn event(&mut self, id: usize, event: EventType) {
        match event {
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

    /// The goal for ticks that ran since the last sample, when nobody could
    /// look. An input active then and now counts as held in between. One
    /// that is new, or gone, says nothing about those ticks. Ask before
    /// `tick`, which takes the next sample.
    pub(crate) fn held(&self, yaw: f32) -> Locomotion {
        let held: Active = self
            .active
            .iter()
            .filter_map(|&(source, action, now)| {
                let before = self
                    .sampled
                    .iter()
                    .find(|(s, a, _)| (*s, *a) == (source, action))?;
                Some((source, action, now.min(before.2)))
            })
            .collect();
        let of = |action| strength(&held, action);
        let jump = if of(Jump) > 0 {
            crate::Jump::SUSTAIN
        } else {
            crate::Jump::NONE
        };
        let (x, z) = (of(MoveRight) - of(MoveLeft), of(Backward) - of(Forward));
        walk(x, z, yaw, jump)
    }

    pub(crate) fn tick(&mut self, yaw: f32) -> Locomotion {
        self.sampled.clone_from(&self.active);
        let mut x = self.strength(MoveRight) - self.strength(MoveLeft);
        let mut z = self.strength(Backward) - self.strength(Forward);

        use crate::Jump as Goal;
        let jump = match (
            std::mem::take(&mut self.jump_requested),
            self.strength(Jump) > 0,
        ) {
            (true, true) => Goal::TAKE_OFF_AND_SUSTAIN,
            (true, false) => Goal::TAKE_OFF,
            (false, true) => Goal::SUSTAIN,
            _ => Goal::NONE,
        };
        if let Some((_, v)) = self.tap[0].take() {
            if self.strength(MoveLeft) == 0 && self.strength(MoveRight) == 0 {
                x = v;
            }
        }
        if let Some((_, v)) = self.tap[1].take() {
            if self.strength(Forward) == 0 && self.strength(Backward) == 0 {
                z = v;
            }
        }
        walk(x, z, yaw, jump)
    }
}

fn strength(active: &Active, action: Binding) -> i8 {
    let strengths = active.iter().filter(|(_, a, _)| *a == action).map(|t| t.2);
    strengths.max().unwrap_or(0)
}

fn walk(x: i8, z: i8, yaw: f32, jump: crate::Jump) -> Locomotion {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let (x, z) = (x as f32, z as f32);
    let scale = 127. / x.hypot(z).max(127.);
    let move_x = ((cos * x + sin * z) * scale).round() as i8;
    let move_z = ((cos * z - sin * x) * scale).round() as i8;
    Locomotion {
        move_x,
        move_z,
        jump,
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
#[path = "control_tests.rs"]
mod tests;
