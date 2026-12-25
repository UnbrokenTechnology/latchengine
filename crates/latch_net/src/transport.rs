//! The seam between a server and its clients, and between servers.
//!
//! A client sends the goals of its local players, each stamped with a tick;
//! the server sends the state after each tick. Game code sees neither:
//! [`server`](crate::server) holds one end and `latch_runtime::Player` the
//! other. [`in_process`](crate::in_process) joins them inside one program. A
//! transport over a socket implements the same two traits.
//!
//! Servers of one world talk through [`PeerEnd`]; see
//! [`exchange`](crate::exchange).

use latch_core::events::Occurred;
use latch_core::scheduler::{EntityBatch, Proposal, StateFrame, TickInputs};
use std::{sync::Arc, time::Duration};

/// What the local players of one client want at one tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputPacket {
    pub tick: u64,
    /// The newest state this client has shown (`StateFrame::tick`): the
    /// state a later transport can send its next difference against.
    pub shown: u64,
    pub goals: Vec<SeatGoal>,
}

/// The goal of one local player, or of one shortcut key. The server decides
/// which actor a seat drives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatGoal {
    pub seat: u32,
    /// In the seat's wire format, checked by the server.
    pub goal: Vec<u8>,
}

/// The state after a tick.
#[derive(Clone)]
pub struct StatePacket {
    pub state: StateFrame,
    /// Events of older ticks that the server ran again before this one,
    /// because an input came late. Shared, so that the server can use its
    /// memory again once nobody reads it.
    pub corrected: Arc<TickEvents>,
}

/// The events of several ticks, oldest first.
#[derive(Clone, Default)]
pub struct TickEvents {
    /// Each tick, and where its events end.
    ticks: Vec<(u64, usize)>,
    events: Vec<Occurred>,
}

impl TickEvents {
    /// Add a tick later than those before.
    pub fn push(&mut self, tick: u64, events: &[Occurred]) {
        self.events.extend_from_slice(events);
        self.ticks.push((tick, self.events.len()));
    }

    /// Hold nothing, and keep the memory.
    pub fn clear(&mut self) {
        self.ticks.clear();
        self.events.clear();
    }

    pub fn first_tick(&self) -> Option<u64> {
        self.ticks.first().map(|&(tick, _)| tick)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, &[Occurred])> {
        let mut start = 0;
        self.ticks.iter().map(move |&(tick, end)| {
            let events = &self.events[start..end];
            start = end;
            (tick, events)
        })
    }
}

/// The other end is gone, and everything it sent has been received.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the other end of the connection is closed")]
pub struct Disconnected;

/// The server's end of one connection. No call may wait for the client: a
/// client that does not keep up loses old states, never the server time.
pub trait ServerEnd: Send {
    /// The next packet that has arrived, if any.
    fn receive(&mut self) -> Result<Option<InputPacket>, Disconnected>;
    fn send(&mut self, packet: StatePacket) -> Result<(), Disconnected>;
}

/// The client's end. No call may wait for the server.
pub trait ClientEnd: Send {
    /// The next packet that has arrived, if any.
    fn receive(&mut self) -> Result<Option<StatePacket>, Disconnected>;
    fn send(&mut self, packet: InputPacket) -> Result<(), Disconnected>;
    /// Call `wake` whenever a state arrives or the server goes away, from
    /// any thread, so that a client can sleep in between. It must return at
    /// once.
    fn wake_with(&mut self, wake: Box<dyn Fn() + Send>);
}

/// What servers of one world send each other. Which packet comes next is
/// fixed, so a packet out of turn is an error, not something to sort out.
#[derive(Clone, Debug)]
pub enum PeerPacket {
    /// Once per new tick.
    Proposal {
        /// Cell side and margin of the sender: both must be the same.
        terms: (i32, i32),
        proposal: Proposal,
    },
    /// At the boundary before `tick`.
    Border {
        tick: u64,
        /// The receiver owns these from this boundary on.
        handed: EntityBatch,
        /// Read-only copies for this one tick, of entities that are near
        /// the receiver's cells and belong to someone else.
        copies: EntityBatch,
    },
    /// The inputs of `tick` for entities the receiver holds copies of.
    Inputs { tick: u64, inputs: TickInputs },
}

/// One server's end of a connection to another. Unlike a client, a server
/// needs every packet: they arrive in order and none is dropped.
pub trait PeerEnd: Send {
    /// Must not wait for the other server.
    fn send(&mut self, packet: PeerPacket) -> Result<(), Disconnected>;
    /// The next packet, or `None` if none came for as long as `patience`.
    fn receive(&mut self, patience: Duration) -> Result<Option<PeerPacket>, Disconnected>;
}
