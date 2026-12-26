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
use std::{collections::VecDeque, sync::Arc, time::Duration};

/// What the local players of one client want at one tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputPacket {
    pub tick: u64,
    /// The newest state this client has shown (`StateFrame::tick`): the
    /// state a later transport can send its next difference against.
    pub shown: u64,
    /// Shared, so that the client can use its memory again once the server
    /// has read it.
    pub goals: Arc<SeatGoals>,
}

/// The goals of the local players and shortcut keys of one client. The server
/// decides which actor a seat drives.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeatGoals {
    /// Each seat, and where its goal ends.
    seats: Vec<(u32, usize)>,
    bytes: Vec<u8>,
}

impl SeatGoals {
    /// Add a goal in the seat's wire format, which the server checks.
    pub fn push(&mut self, seat: u32, goal: &[u8]) {
        self.bytes.extend_from_slice(goal);
        self.seats.push((seat, self.bytes.len()));
    }

    pub fn len(&self) -> usize {
        self.seats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seats.is_empty()
    }

    /// Each seat with its goal, in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &[u8])> {
        let mut start = 0;
        self.seats.iter().map(move |&(seat, end)| {
            let goal = &self.bytes[start..end];
            start = end;
            (seat, goal)
        })
    }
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

/// A list sent again and again with other contents.
pub trait Resent: Default {
    /// How much it holds, in each of its two parts.
    fn size(&self) -> [usize; 2];
    /// Hold nothing, and have room for this much.
    fn empty(&mut self, room: [usize; 2]);
}
impl Resent for TickEvents {
    fn size(&self) -> [usize; 2] {
        [self.ticks.len(), self.events.len()]
    }
    fn empty(&mut self, [ticks, events]: [usize; 2]) {
        self.ticks.clear();
        self.ticks.reserve(ticks);
        self.events.clear();
        self.events.reserve(events);
    }
}
impl Resent for SeatGoals {
    fn size(&self) -> [usize; 2] {
        [self.seats.len(), self.bytes.len()]
    }
    fn empty(&mut self, [seats, bytes]: [usize; 2]) {
        self.seats.clear();
        self.seats.reserve(seats);
        self.bytes.clear();
        self.bytes.reserve(bytes);
    }
}

/// A receiver that holds on to more lists than this keeps their memory.
const MOST_LISTS: usize = 64;

/// The lists sent last. One that no receiver holds any more is filled again.
#[derive(Default)]
pub struct Outbox<T> {
    /// The newest last.
    lists: VecDeque<Arc<T>>,
    /// The most any list held: they take turns, so each needs that room.
    most: [usize; 2],
}
impl<T: Resent> Outbox<T> {
    /// An empty list to fill and then send with [`last`](Self::last).
    pub fn start(&mut self) -> &mut T {
        if let Some(last) = self.lists.back() {
            let [a, b] = last.size();
            self.most = [self.most[0].max(a), self.most[1].max(b)];
        }
        // The oldest is let go of first.
        let oldest = self.lists.front_mut();
        let free = oldest.is_some_and(|list| Arc::get_mut(list).is_some());
        let list = if free { self.lists.pop_front() } else { None };
        while self.lists.len() >= MOST_LISTS {
            self.lists.pop_front();
        }
        self.lists.push_back(list.unwrap_or_default());
        let list = self.lists.back_mut().and_then(Arc::get_mut);
        let list = list.expect("held by nobody else");
        list.empty(self.most);
        list
    }

    /// The list started last.
    pub fn last(&self) -> Arc<T> {
        self.lists.back().cloned().unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(outbox: &mut Outbox<SeatGoals>, count: u32) -> Arc<SeatGoals> {
        let goals = outbox.start();
        assert!(goals.is_empty());
        (0..count).for_each(|seat| goals.push(seat, &[seat as u8; 3]));
        outbox.last()
    }

    /// A list somebody still reads is left alone; one that came back has the
    /// room of the longest.
    #[test]
    fn lists_are_filled_again_when_nobody_reads_them() {
        let mut outbox = Outbox::default();
        let held = fill(&mut outbox, 2);
        let copy = (*held).clone();
        drop(fill(&mut outbox, 1));
        drop(fill(&mut outbox, 50));
        assert_eq!(outbox.lists.len(), 3);
        assert_eq!(*held, copy);
        assert_eq!(held.iter().last(), Some((1, &[1u8; 3][..])));
        drop(held);
        for _ in 0..3 {
            let list = fill(&mut outbox, 1);
            assert!(list.seats.capacity() >= 50 && list.bytes.capacity() >= 150);
        }
        assert_eq!(outbox.lists.len(), 3);
    }
}
