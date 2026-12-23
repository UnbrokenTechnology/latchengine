//! Collect local events once and publish immutable samples to any number of actors.
use crate::{Camera, Controls, Intent, KeyCode, Locomotion, Source};
use latch_core::{scheduler::Simulation, Key};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
struct Local<T>(Rc<Cell<T>>);
impl<T: Intent> Source<T> for Local<T> {
    fn intent(&self, _: Key, _: &Simulation) -> T {
        self.0.get()
    }
    /// The seat's sample is of now: a tick run again gets what was kept.
    fn live(&self) -> bool {
        true
    }
}
#[derive(Default)]
pub struct Devices {
    seats: Vec<(Controls, Rc<Cell<Locomotion>>)>,
    shortcuts: Vec<Shortcut>,
    focused: Option<bool>,
}
struct Shortcut {
    key: KeyCode,
    down: bool,
    tapped: bool,
    publish: Box<dyn Fn(bool)>,
}
impl Devices {
    pub fn has_players(&self) -> bool {
        !self.seats.is_empty()
    }
    /// Events fan out by layout. The first seat also owns camera orbit.
    pub fn add(&mut self, mut controls: Controls) -> impl Source<Locomotion> + Clone {
        controls.focus(self.focused.unwrap_or(true));
        let sample = Rc::new(Cell::new(Locomotion::default()));
        self.seats.push((controls, sample.clone()));
        Local(sample)
    }
    /// Repossess with an existing local layout without registering it again.
    pub fn local(&self, seat: usize) -> impl Source<Locomotion> + Clone {
        Local(self.seats[seat].1.clone())
    }
    pub fn controls(&mut self, seat: usize) -> &mut Controls {
        &mut self.seats[seat].0
    }
    /// Request a custom goal during a key's active ticks, including a short tap.
    pub fn bind<T: Intent>(&mut self, key: KeyCode, goal: T) -> impl Source<T> + Clone {
        let sample = Rc::new(Cell::new(T::default()));
        let writer = sample.clone();
        self.shortcuts.push(Shortcut {
            key,
            down: false,
            tapped: false,
            publish: Box::new(move |active| writer.set(if active { goal } else { T::default() })),
        });
        Local(sample)
    }
    pub fn key(&mut self, key: KeyCode, down: bool) {
        if self.focused == Some(false) {
            return;
        }
        for (seat, _) in &mut self.seats {
            seat.key(key, down);
        }
        for shortcut in self.shortcuts.iter_mut().filter(|s| s.key == key) {
            shortcut.down = down;
            shortcut.tapped |= down;
        }
    }
    pub fn focus(&mut self, focused: bool) {
        self.focused = Some(focused);
        for (seat, _) in &mut self.seats {
            seat.focus(focused);
        }
        if !focused {
            for s in &mut self.shortcuts {
                s.down = false;
                s.tapped = false;
            }
        }
    }
    pub(crate) fn publish(&mut self, yaw: f32) {
        for (seat, sample) in &mut self.seats {
            sample.set(seat.tick(yaw));
        }
        for s in &mut self.shortcuts {
            (s.publish)(s.down || s.tapped);
            s.tapped = false;
        }
    }
    pub(crate) fn poll(&mut self, pads: &mut gilrs::Gilrs) {
        while let Some(event) = pads.next_event() {
            for (seat, _) in &mut self.seats {
                if seat.gamepads {
                    seat.event(event.id.into(), event.event);
                }
            }
        }
        pads.inc();
    }
    pub(crate) fn orbit(&self, camera: &mut Camera, seconds: f32) {
        if let Some((seat, _)) = self.seats.first() {
            seat.orbit(camera, seconds);
        }
    }
    pub(crate) fn drag(&mut self, down: bool) {
        if let Some((seat, _)) = self.seats.first_mut() {
            seat.drag(down);
        }
    }
    pub(crate) fn mouse(&mut self, x: f64, y: f64, camera: &mut Camera) {
        if let Some((seat, _)) = self.seats.first_mut() {
            seat.mouse(x, y, camera);
        }
    }
}
