//! Collect local events once and publish immutable samples to any number of actors.
use crate::{Camera, Controls, Intent, KeyCode, Locomotion, Source, WireIntent};
use latch_net::transport::SeatGoal;
use latch_services::seat::{Inlet, Seat};

/// Seats and shortcuts share one numbering, in the order they were made:
/// it is their seat number on the wire.
#[derive(Default)]
pub struct Devices {
    seats: Vec<(Controls, u32, Seat<Locomotion>)>,
    shortcuts: Vec<Shortcut>,
    made: u32,
    focused: Option<bool>,
}
struct Shortcut {
    key: KeyCode,
    number: u32,
    down: bool,
    tapped: bool,
    /// Was it down at the last sample?
    sampled: bool,
    publish: Box<dyn Fn(bool)>,
    serve: Box<dyn Fn() -> Inlet>,
}
impl Devices {
    pub fn has_players(&self) -> bool {
        !self.seats.is_empty()
    }
    /// Events fan out by layout. The first seat also owns camera orbit.
    pub fn add(&mut self, mut controls: Controls) -> impl Source<Locomotion> + Clone {
        controls.focus(self.focused.unwrap_or(true));
        let seat = Seat::default();
        let number = self.number();
        self.seats.push((controls, number, seat.clone()));
        seat
    }
    fn number(&mut self) -> u32 {
        self.made += 1;
        self.made - 1
    }
    /// Repossess with an existing local layout without registering it again.
    pub fn local(&self, seat: usize) -> impl Source<Locomotion> + Clone {
        self.seats[seat].2.clone()
    }
    pub fn controls(&mut self, seat: usize) -> &mut Controls {
        &mut self.seats[seat].0
    }
    /// Request a custom goal during a key's active ticks, including a short tap.
    pub fn bind<T: Intent>(&mut self, key: KeyCode, goal: T) -> impl Source<T> + Clone {
        let seat = Seat::default();
        let (writer, served) = (seat.clone(), seat.clone());
        let number = self.number();
        self.shortcuts.push(Shortcut {
            key,
            number,
            down: false,
            tapped: false,
            sampled: false,
            publish: Box::new(move |active| writer.set(if active { goal } else { T::default() })),
            // Both sides know the goal, so only the key's state travels.
            serve: Box::new(move || {
                served.serve(move |bytes| match bytes {
                    [0] => Some(T::default()),
                    [1] => Some(goal),
                    _ => None,
                })
            }),
        });
        seat
    }
    pub fn key(&mut self, key: KeyCode, down: bool) {
        if self.focused == Some(false) {
            return;
        }
        for (seat, ..) in &mut self.seats {
            seat.key(key, down);
        }
        for shortcut in self.shortcuts.iter_mut().filter(|s| s.key == key) {
            shortcut.down = down;
            shortcut.tapped |= down;
        }
    }
    pub fn focus(&mut self, focused: bool) {
        self.focused = Some(focused);
        for (seat, ..) in &mut self.seats {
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
        for (controls, _, seat) in &mut self.seats {
            seat.set(controls.tick(yaw));
        }
        for s in &mut self.shortcuts {
            (s.publish)(s.down || s.tapped);
            s.tapped = false;
            s.sampled = s.down;
        }
    }
    /// The game moves to a server: from now on its sources get the goals
    /// that come in here, one inlet per seat number.
    pub(crate) fn serve(&self) -> Vec<Inlet> {
        let seats = self.seats.iter().map(|(_, number, seat)| {
            let decode = <Locomotion as WireIntent>::decode;
            (*number, seat.serve(decode))
        });
        let shortcuts = self.shortcuts.iter().map(|s| (s.number, (s.serve)()));
        let mut inlets: Vec<_> = seats.chain(shortcuts).collect();
        inlets.sort_by_key(|(number, _)| *number);
        inlets.into_iter().map(|(_, inlet)| inlet).collect()
    }
    /// What every seat wanted in ticks that ran since the last `sample`:
    /// only what was held then and still is. Ask before the next `sample`.
    pub(crate) fn held(&self, yaw: f32) -> Vec<SeatGoal> {
        let shortcuts = self.shortcuts.iter().map(|s| SeatGoal {
            seat: s.number,
            goal: vec![u8::from(s.down && s.sampled)],
        });
        let seats = self.seats.iter().map(|(controls, number, _)| SeatGoal {
            seat: *number,
            goal: controls.held(yaw).encode().to_vec(),
        });
        shortcuts.chain(seats).collect()
    }
    /// What every seat wants now, to send to the server.
    pub(crate) fn sample(&mut self, yaw: f32) -> Vec<SeatGoal> {
        let shortcuts = self.shortcuts.iter().map(|s| SeatGoal {
            seat: s.number,
            goal: vec![u8::from(s.down || s.tapped)],
        });
        let mut goals: Vec<_> = shortcuts.collect();
        self.publish(yaw);
        goals.extend(self.seats.iter().map(|(_, number, seat)| SeatGoal {
            seat: *number,
            goal: seat.get().encode().to_vec(),
        }));
        goals
    }
    pub(crate) fn poll(&mut self, pads: &mut gilrs::Gilrs) {
        while let Some(event) = pads.next_event() {
            for (seat, ..) in &mut self.seats {
                if seat.gamepads {
                    seat.event(event.id.into(), event.event);
                }
            }
        }
        pads.inc();
    }
    pub(crate) fn orbit(&self, camera: &mut Camera, seconds: f32) {
        if let Some((seat, ..)) = self.seats.first() {
            seat.orbit(camera, seconds);
        }
    }
    pub(crate) fn drag(&mut self, down: bool) {
        if let Some((seat, ..)) = self.seats.first_mut() {
            seat.drag(down);
        }
    }
    pub(crate) fn mouse(&mut self, x: f64, y: f64, camera: &mut Camera) {
        if let Some((seat, ..)) = self.seats.first_mut() {
            seat.mouse(x, y, camera);
        }
    }
}
