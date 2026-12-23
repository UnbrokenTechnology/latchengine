//! The seam between a server and its clients.
//!
//! A client sends the goals of its local players, each stamped with a tick;
//! the server sends the state after each tick. Game code sees neither:
//! `latch_services::server` holds one end and `latch_runtime::Player` the
//! other. [`in_process`](crate::in_process) joins them inside one program. A
//! transport over a socket implements the same two traits.

use latch_core::events::Occurred;
use latch_core::scheduler::StateFrame;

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
    /// because an input came late. Oldest first.
    pub corrected: Vec<TickEvents>,
}

#[derive(Clone)]
pub struct TickEvents {
    pub tick: u64,
    pub events: Vec<Occurred>,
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
