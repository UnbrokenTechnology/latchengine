//! The client's half: devices in, picture and sound out. No simulation.
use crate::{playout::PlayoutClock, Cues, Devices, Result, Scene};
use latch_core::{
    scheduler::{Simulation, View, ROLLBACK_TICKS},
    time::MAX_TICKS_PER_FRAME,
};
use latch_net::transport::{ClientEnd, InputPacket, Outbox, SeatGoals, StatePacket};
use std::{collections::VecDeque, ops::Range, time::Instant};

/// A client that plays on a server. It holds no `Game`: it sends what its
/// devices ask for, stamped with a tick, and shows the states it receives.
/// [`Client::split`](crate::Client::split) makes one.
pub struct Player {
    pub devices: Devices,
    pub scene: Scene,
    pub cues: Cues,
    pub title: String,
    view: View,
    link: Box<dyn ClientEnd>,
    /// The tick after the last one an input was sent for.
    next_input: Option<u64>,
    goals: Outbox<SeatGoals>,
    waiting: VecDeque<StatePacket>,
    connected: bool,
    clock: PlayoutClock,
    pub(crate) every_state: bool,
}

impl Player {
    pub(crate) fn new(
        devices: Devices,
        scene: Scene,
        cues: Cues,
        title: String,
        link: impl ClientEnd + 'static,
    ) -> Self {
        Self {
            devices,
            scene,
            cues,
            title,
            view: View::new(),
            link: Box::new(link),
            next_input: None,
            goals: Outbox::default(),
            waiting: VecDeque::new(),
            connected: true,
            clock: PlayoutClock::default(),
            every_state: false,
        }
    }

    /// The state shown now.
    pub fn state(&self) -> &Simulation {
        self.view.state()
    }

    /// Is the server there, or a state of it still to be shown?
    pub fn is_connected(&self) -> bool {
        self.connected || !self.waiting.is_empty()
    }

    /// How far to draw between the last two states shown.
    pub fn alpha(&self, now: Instant) -> f32 {
        self.clock.alpha(now)
    }

    /// Call `wake` from another thread when there is something to update.
    pub fn wake_with(&mut self, wake: impl Fn() + Send + 'static) {
        self.link.wake_with(Box::new(wake));
    }

    /// Take what has arrived, answer it with the devices' goals, and show
    /// it. `observe` sees every state shown; its tick number is the next
    /// tick to run. Never waits. After a stall only the newest four states
    /// are shown; of older ones only the events are looked at.
    pub fn update(&mut self, now: Instant, mut observe: impl FnMut(&Simulation)) -> Result<()> {
        while self.connected {
            match self.link.receive() {
                Ok(Some(packet)) => {
                    self.clock.arrived(packet.state.tick(), now);
                    self.waiting.push_back(packet);
                }
                Ok(None) => break,
                Err(_) => self.connected = false,
            }
        }
        if let Some(newest) = self.waiting.back() {
            let next = newest.state.tick();
            self.send_inputs(next);
        }
        while let Some(packet) = self.waiting.pop_front() {
            if self.every_state || self.waiting.len() < MAX_TICKS_PER_FRAME as usize {
                self.show(&packet)?;
                observe(self.view.state());
            } else {
                self.skip(&packet);
            }
        }
        Ok(())
    }

    /// A sample of the devices for the tick the server runs next. Ticks it
    /// ran since the last sample (the window hung) get only what was held
    /// then and still is. A key that is new, or was tapped, counts for the
    /// newest tick alone. The late goals go through the server's rollback;
    /// those too old for that are not worth sending.
    fn send_inputs(&mut self, next: u64) {
        let from = self.next_input.unwrap_or(next);
        if from > next || !self.connected {
            return;
        }
        let yaw = self.scene.camera.heading();
        let shown = self.view.tick().unwrap_or(0);
        let oldest = from.max(next.saturating_sub(ROLLBACK_TICKS));
        if oldest < next {
            // Known only until the next sample is taken.
            self.devices.held(yaw, self.goals.start());
            self.send(oldest..next, shown);
        }
        self.devices.sample(yaw, self.goals.start());
        self.send(next..next + 1, shown);
        self.next_input = Some(next + 1);
    }

    /// Send the goals started last, for each of these ticks.
    fn send(&mut self, ticks: Range<u64>, shown: u64) {
        for tick in ticks {
            let goals = self.goals.last();
            let packet = InputPacket { tick, shown, goals };
            if self.link.send(packet).is_err() {
                // States that came before the end are still to be received.
                break;
            }
        }
    }

    fn show(&mut self, packet: &StatePacket) -> Result<()> {
        self.view.show(&packet.state)?;
        self.clock.show(packet.state.tick());
        let state = self.view.state();
        self.cues.observe(state, &mut self.scene);
        self.cues
            .corrected(state, &mut self.scene, &packet.corrected);
        self.scene.capture(state);
        self.cues.present(state, &mut self.scene);
        Ok(())
    }

    fn skip(&mut self, packet: &StatePacket) {
        let state = self.view.state();
        let completed = packet.state.tick().saturating_sub(1);
        self.cues
            .corrected(state, &mut self.scene, &packet.corrected);
        self.cues
            .missed(state, &mut self.scene, completed, packet.state.events());
    }
}
