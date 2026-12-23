//! A local player's place, on both sides of a connection.

use crate::intents::{Intent, InvalidPacket, Remote, Source};
use latch_core::{scheduler::Simulation, Key};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
};

/// The goal of a device: a keyboard layout, a pad, one shortcut key.
///
/// In a game that steps in the same loop as its devices the seat answers
/// with the goal `set` last. Once its game moved to a server
/// ([`serve`](Self::serve)), the copy the sources hold there answers with
/// the goals received for each tick, like [`Remote`], and `get` still reads
/// the device on the client's side.
#[derive(Clone)]
pub struct Seat<T>(Arc<State<T>>);

struct State<T> {
    now: Mutex<T>,
    served: AtomicBool,
    received: Remote<T>,
}

impl<T: Intent> Default for Seat<T> {
    fn default() -> Self {
        Self(Arc::new(State {
            now: Mutex::new(T::default()),
            served: AtomicBool::new(false),
            received: Remote::default(),
        }))
    }
}

impl<T: Intent> Seat<T> {
    pub fn set(&self, goal: T) {
        *self.0.now.lock().unwrap_or_else(PoisonError::into_inner) = goal;
    }

    pub fn get(&self) -> T {
        *self.0.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// From now on answer with what comes in through the returned inlet.
    pub fn serve(&self, decode: impl Fn(&[u8]) -> Option<T> + Send + 'static) -> Inlet {
        self.0.served.store(true, Ordering::Release);
        let received = self.0.received.clone();
        Inlet(Box::new(move |tick, bytes| {
            let goal = decode(bytes).ok_or(InvalidPacket)?;
            Ok(received.receive_goal(tick, goal))
        }))
    }

    fn served(&self) -> bool {
        self.0.served.load(Ordering::Acquire)
    }
}

impl<T: Intent> Source<T> for Seat<T> {
    fn intent(&self, actor: Key, state: &Simulation) -> T {
        if self.served() {
            self.0.received.intent(actor, state)
        } else {
            self.get()
        }
    }
    /// A device is read as it is now: a tick run again gets what was kept.
    /// Received goals carry their tick and can be asked again.
    fn live(&self) -> bool {
        !self.served()
    }
    fn revised(&self) -> BTreeSet<u64> {
        if self.served() {
            self.0.received.revised()
        } else {
            BTreeSet::new()
        }
    }
}

type Accept = dyn Fn(u64, &[u8]) -> Result<bool, InvalidPacket> + Send;

/// The server's way in for the goals of one seat.
pub struct Inlet(Box<Accept>);
impl Inlet {
    /// Check and keep the goal for `tick`. Does the seat now answer
    /// differently for that tick than before?
    pub fn receive(&self, tick: u64, bytes: &[u8]) -> Result<bool, InvalidPacket> {
        (self.0)(tick, bytes)
    }
}
