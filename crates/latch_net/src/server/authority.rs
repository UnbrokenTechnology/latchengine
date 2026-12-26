//! The one place where a game's state is decided.

use crate::intents::Sources;
use crate::seat::Inlet;
use crate::transport::{InputPacket, Outbox, ServerEnd, StatePacket, TickEvents};
use latch_core::scheduler::{SimError, Simulation};
use latch_core::Game;

/// How far ahead of the next tick an input may be stamped: 64 ticks, about
/// one second. A client cannot fill the server's memory with the future.
pub const INPUT_AHEAD_TICKS: u64 = 64;

type Observer = Box<dyn FnMut(u64, &Simulation) + Send>;

/// The authoritative game, its sources and its connection to a client.
///
/// [`step`](Self::step) is one server tick: take the inputs that have
/// arrived, run the tick, send the state. A late input goes through the
/// game's rollback (`docs/rollback.md`). It has no clock and never waits;
/// [`Server`](super::Server) steps it in real time on its own thread.
pub struct Authority {
    pub game: Game,
    pub sources: Sources,
    seats: Vec<Inlet>,
    /// `None` once either side has ended the connection.
    link: Option<Box<dyn ServerEnd>>,
    first: u64,
    acknowledged: Option<u64>,
    refused: u64,
    observer: Option<Observer>,
    /// The lists sent with the last states.
    corrected: Outbox<TickEvents>,
}

impl Authority {
    /// `seats[n]` takes the goals of the client's seat `n`.
    pub fn new(
        game: Game,
        sources: Sources,
        seats: Vec<Inlet>,
        link: impl ServerEnd + 'static,
    ) -> Self {
        Self {
            first: game.next_tick(),
            game,
            sources,
            seats,
            link: Some(Box::new(link)),
            acknowledged: None,
            refused: 0,
            observer: None,
            corrected: Outbox::default(),
        }
    }

    /// See every completed tick, the ticks run again included, on the
    /// thread that steps. Time spent here is time of the server.
    pub fn observe(&mut self, observer: impl FnMut(u64, &Simulation) + Send + 'static) {
        self.observer = Some(Box::new(observer));
    }

    /// The newest state the client says it has shown.
    pub fn acknowledged(&self) -> Option<u64> {
        self.acknowledged
    }

    /// Goals refused: older than the rollback window, too far ahead, for no
    /// seat, or not in the seat's format.
    pub fn refused(&self) -> u64 {
        self.refused
    }

    /// Send the state as it is, for a client that has none yet.
    pub fn publish(&mut self) {
        self.corrected.start();
        self.send();
    }

    /// End the connection. The game goes on, with idle seats.
    pub fn disconnect(&mut self) {
        self.link = None;
    }

    pub fn step(&mut self) -> Result<(), SimError> {
        self.take_inputs();
        let new = self.game.next_tick();
        // For the events of the ticks that run again.
        let corrected = self.corrected.start();
        let observer = &mut self.observer;
        self.sources.step_observed(&mut self.game, |tick, state| {
            if tick < new {
                corrected.push(tick, state.events());
            }
            if let Some(observer) = observer {
                observer(tick, state);
            }
        })?;
        self.send();
        Ok(())
    }

    fn send(&mut self) {
        if let Some(link) = &mut self.link {
            let state = self.game.publish();
            let corrected = self.corrected.last();
            if link.send(StatePacket { state, corrected }).is_err() {
                self.link = None;
            }
        }
    }

    fn take_inputs(&mut self) {
        // As many as are there now: a client that keeps sending cannot hold
        // the tick up for longer than this.
        for _ in 0..4 * INPUT_AHEAD_TICKS {
            let packet = self.link.as_mut().map(|link| link.receive());
            match packet {
                Some(Ok(Some(packet))) => self.take(&packet),
                _ => break,
            }
        }
    }

    fn take(&mut self, packet: &InputPacket) {
        let next = self.game.next_tick();
        if packet.shown <= next {
            self.acknowledged = self.acknowledged.max(Some(packet.shown));
        }
        let tick = packet.tick;
        // Before the first tick there was another game, or none.
        let oldest = self.game.oldest_open_tick().max(self.first);
        if tick < oldest || tick > next + INPUT_AHEAD_TICKS {
            self.refused += packet.goals.len() as u64;
            return;
        }
        for (seat, goal) in packet.goals.iter() {
            let seat = self.seats.get(seat as usize);
            match seat.map(|seat| seat.receive(tick, goal)) {
                // The seat may have changed hands since `tick`, so its
                // source need not be asked again by itself. The tick is
                // open: this cannot be refused.
                Some(Ok(true)) if self.game.rerun_from(tick).is_ok() => {}
                Some(Ok(false)) => {}
                _ => self.refused += 1,
            }
        }
    }
}
