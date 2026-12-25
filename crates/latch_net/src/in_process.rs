//! Client and server in one program: two queues, and states passed by
//! reference count instead of copied. And several servers in one program.

use crate::transport::{
    ClientEnd, Disconnected, InputPacket, PeerEnd, PeerPacket, ServerEnd, StatePacket,
};
use crate::NodeId;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// States waiting for a client that does not keep up: 16 ticks, 256 ms.
/// The oldest is dropped for a new one, so a stalled client costs a fixed
/// amount of memory and finds the present when it comes back.
pub const STATES_WAITING: usize = 16;

/// Inputs waiting for a server that does not run.
const INPUTS_WAITING: usize = 1024;

struct Link {
    inputs: Mutex<VecDeque<InputPacket>>,
    states: Mutex<VecDeque<StatePacket>>,
    capacity: usize,
    wake: Mutex<Option<Box<dyn Fn() + Send>>>,
    client_gone: AtomicBool,
    server_gone: AtomicBool,
}

pub struct ServerSide(Arc<Link>);
pub struct ClientSide(Arc<Link>);

/// The two ends of one connection.
pub fn pair() -> (ServerSide, ClientSide) {
    pair_holding(STATES_WAITING)
}

/// As [`pair`], with room for `states` states that wait for the client (at
/// least one). For a recording that must not miss a tick.
pub fn pair_holding(states: usize) -> (ServerSide, ClientSide) {
    let link = Arc::new(Link {
        inputs: Mutex::default(),
        states: Mutex::default(),
        capacity: states.max(1),
        wake: Mutex::new(None),
        client_gone: AtomicBool::new(false),
        server_gone: AtomicBool::new(false),
    });
    (ServerSide(link.clone()), ClientSide(link))
}

/// The queues stay whole when a holder panics: every change is one push or pop.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Add at the end; the oldest leaves when there is no room. It is returned
/// so that the caller frees it after the lock is released.
fn push<T>(queue: &Mutex<VecDeque<T>>, capacity: usize, packet: T) -> Option<T> {
    let mut queue = lock(queue);
    let oldest = if queue.len() >= capacity {
        queue.pop_front()
    } else {
        None
    };
    queue.push_back(packet);
    oldest
}

/// What was sent before the other end went away still arrives.
fn pop<T>(queue: &Mutex<VecDeque<T>>, gone: &AtomicBool) -> Result<Option<T>, Disconnected> {
    // Read before the queue: nothing is pushed after this is set.
    let gone = gone.load(Ordering::Acquire);
    match lock(queue).pop_front() {
        Some(packet) => Ok(Some(packet)),
        None if gone => Err(Disconnected),
        None => Ok(None),
    }
}

impl Link {
    fn wake(&self) {
        if let Some(wake) = lock(&self.wake).as_ref() {
            wake();
        }
    }
}

impl ServerEnd for ServerSide {
    fn receive(&mut self) -> Result<Option<InputPacket>, Disconnected> {
        pop(&self.0.inputs, &self.0.client_gone)
    }
    fn send(&mut self, packet: StatePacket) -> Result<(), Disconnected> {
        if self.0.client_gone.load(Ordering::Acquire) {
            return Err(Disconnected);
        }
        drop(push(&self.0.states, self.0.capacity, packet));
        self.0.wake();
        Ok(())
    }
}
impl Drop for ServerSide {
    fn drop(&mut self) {
        self.0.server_gone.store(true, Ordering::Release);
        self.0.wake();
    }
}

impl ClientEnd for ClientSide {
    fn receive(&mut self) -> Result<Option<StatePacket>, Disconnected> {
        pop(&self.0.states, &self.0.server_gone)
    }
    fn send(&mut self, packet: InputPacket) -> Result<(), Disconnected> {
        if self.0.server_gone.load(Ordering::Acquire) {
            return Err(Disconnected);
        }
        drop(push(&self.0.inputs, INPUTS_WAITING, packet));
        Ok(())
    }
    fn wake_with(&mut self, wake: Box<dyn Fn() + Send>) {
        *lock(&self.0.wake) = Some(wake);
    }
}
impl Drop for ClientSide {
    fn drop(&mut self) {
        self.0.client_gone.store(true, Ordering::Release);
        *lock(&self.0.wake) = None;
        // Nobody will show these any more.
        drop(std::mem::take(&mut *lock(&self.0.states)));
    }
}

/// One end of a connection between two servers. Nothing is dropped; the
/// servers run in step, so no more than the packets of one tick wait.
pub struct PeerSide {
    to: Arc<Pipe>,
    from: Arc<Pipe>,
}

/// One direction. A queue of its own and not a `std` channel, which asks for
/// fresh memory again and again.
#[derive(Default)]
struct Pipe {
    packets: Mutex<VecDeque<PeerPacket>>,
    arrived: Condvar,
    /// One of the two ends is gone. Set while `packets` is locked.
    closed: AtomicBool,
}

/// The two ends of a connection between two servers.
pub fn peers() -> (PeerSide, PeerSide) {
    let (there, back) = (Arc::<Pipe>::default(), Arc::<Pipe>::default());
    let a = PeerSide {
        to: there.clone(),
        from: back.clone(),
    };
    let b = PeerSide {
        to: back,
        from: there,
    };
    (a, b)
}

/// A connection between every two of `nodes`: for each node, in the order
/// given, its ends and who is at the other.
pub fn mesh(nodes: &[NodeId]) -> Vec<Vec<(NodeId, PeerSide)>> {
    let mut ends: Vec<Vec<(NodeId, PeerSide)>> = nodes.iter().map(|_| Vec::new()).collect();
    for a in 0..nodes.len() {
        for b in a + 1..nodes.len() {
            let (at_a, at_b) = peers();
            ends[a].push((nodes[b], at_a));
            ends[b].push((nodes[a], at_b));
        }
    }
    ends
}

impl PeerEnd for PeerSide {
    fn send(&mut self, packet: PeerPacket) -> Result<(), Disconnected> {
        let mut packets = lock(&self.to.packets);
        if self.to.closed.load(Ordering::Acquire) {
            return Err(Disconnected);
        }
        packets.push_back(packet);
        drop(packets);
        self.to.arrived.notify_one();
        Ok(())
    }
    fn receive(&mut self, patience: Duration) -> Result<Option<PeerPacket>, Disconnected> {
        let closed = || self.from.closed.load(Ordering::Acquire);
        let packets = lock(&self.from.packets);
        let wait = |packets: &mut VecDeque<PeerPacket>| packets.is_empty() && !closed();
        let waited = self
            .from
            .arrived
            .wait_timeout_while(packets, patience, wait);
        let (mut packets, _) = waited.unwrap_or_else(|poisoned| poisoned.into_inner());
        // What was sent before the other end went away still arrives.
        match packets.pop_front() {
            Some(packet) => Ok(Some(packet)),
            None if closed() => Err(Disconnected),
            None => Ok(None),
        }
    }
}
impl Drop for PeerSide {
    fn drop(&mut self) {
        for pipe in [&self.to, &self.from] {
            let packets = lock(&pipe.packets);
            pipe.closed.store(true, Ordering::Release);
            drop(packets);
            pipe.arrived.notify_all();
        }
    }
}
