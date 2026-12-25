//! The exchange between the servers of one world (`docs/border-exchange.md`).

use crate::territory::{ExchangeError, Sorted, Territory};
use crate::transport::{PeerEnd, PeerPacket};
use crate::NodeId;
use latch_core::scheduler::{EntityBatch, Neighbours, Proposal, SimError, Simulation, TickInputs};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a server waits for the packet of another one before it gives
/// up. Not a tick budget: it only ends a wait that would never end.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// One server's side of the exchange with all others. Give it to its game
/// with `Game::join`.
///
/// Per new tick every server sends every other one its proposal (late and
/// new inputs), and per tick run a border packet (entities handed over, and
/// copies) and an input packet (what its sources want for entities copied
/// elsewhere), and waits for theirs. So all servers run the same tick at
/// the same time, and go back together when an input came late to one.
pub struct BorderExchange {
    territory: Territory,
    /// Every server of the world, ascending; `nodes[me]` is this one.
    nodes: Vec<NodeId>,
    me: usize,
    /// In the order of `nodes`, without this one.
    peers: Vec<Peer>,
    patience: Duration,
    waited: Duration,
    traffic: TrafficMeter,
    // Memory for the next tick.
    sorted: Sorted,
    /// Per server in the order of `nodes`. What a server sent takes the
    /// place of what was sent to it, so that the memory goes back and forth.
    packets: Vec<Packet>,
    shares: Vec<TickInputs>,
}

#[derive(Default)]
struct Packet {
    handed: EntityBatch,
    copies: EntityBatch,
}

struct Peer {
    node: usize,
    link: Box<dyn PeerEnd>,
}

/// What went over the borders of one server, summed over every tick run,
/// ticks run again included.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
    /// Boundaries at which this server exchanged.
    pub exchanges: u64,
    /// Entities that left for another server, and that came in.
    pub handed_out: u64,
    pub handed_in: u64,
    /// Copies sent and held, a copy per tick and server.
    pub copies_out: u64,
    pub copies_held: u64,
    /// Component bytes sent.
    pub bytes_out: u64,
    /// Time to find what to send and copy it, and to take in what came.
    pub sending: Duration,
    pub receiving: Duration,
    /// Time spent waiting for the other servers.
    pub waiting: Duration,
}

/// Reads the [`Traffic`] of an exchange that a game already owns.
#[derive(Clone, Default)]
pub struct TrafficMeter(Arc<Mutex<Traffic>>);
impl TrafficMeter {
    pub fn read(&self) -> Traffic {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn count(&self, count: impl FnOnce(&mut Traffic)) {
        count(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl BorderExchange {
    /// `peers` are the connections to all other servers, each with the
    /// server at its other end.
    pub fn new<P: PeerEnd + 'static>(
        me: NodeId,
        territory: Territory,
        peers: impl IntoIterator<Item = (NodeId, P)>,
    ) -> Self {
        let mut links: Vec<(NodeId, Box<dyn PeerEnd>)> = Vec::new();
        for (node, link) in peers {
            links.push((node, Box::new(link)));
        }
        links.sort_by_key(|(node, _)| *node);
        let mut nodes: Vec<NodeId> = links.iter().map(|(node, _)| *node).collect();
        nodes.push(me);
        nodes.sort_unstable();
        let index = |node: NodeId| nodes.iter().position(|&n| n == node).expect("listed");
        let peers = links.into_iter().map(|(node, link)| Peer {
            node: index(node),
            link,
        });
        Self {
            peers: peers.collect(),
            me: index(me),
            sorted: Sorted::default(),
            packets: nodes.iter().map(|_| Packet::default()).collect(),
            shares: vec![TickInputs::new(); nodes.len()],
            nodes,
            territory,
            patience: PATIENCE,
            waited: Duration::ZERO,
            traffic: TrafficMeter::default(),
        }
    }

    /// Give up on a silent server after this long.
    pub fn with_patience(mut self, patience: Duration) -> Self {
        self.patience = patience;
        self
    }

    pub fn traffic(&self) -> TrafficMeter {
        self.traffic.clone()
    }

    /// The next packet of `self.peers[peer]`.
    fn next(&mut self, peer: usize, tick: u64) -> Result<PeerPacket, SimError> {
        let start = Instant::now();
        let packet = self.peers[peer].link.receive(self.patience);
        let waited = start.elapsed();
        self.waited += waited;
        self.traffic.count(|t| t.waiting += waited);
        match packet {
            Ok(Some(packet)) => Ok(packet),
            Ok(None) => Err(ExchangeError::Silent {
                node: self.nodes[self.peers[peer].node],
                tick,
                millis: self.patience.as_millis() as u64,
            }
            .into()),
            Err(_) => Err(SimError::NeighbourGone),
        }
    }

    fn out_of_turn(&self, peer: usize, tick: u64) -> SimError {
        let node = self.nodes[self.peers[peer].node];
        ExchangeError::OutOfTurn { node, tick }.into()
    }

    fn send(&mut self, peer: usize, packet: PeerPacket) -> Result<(), SimError> {
        let sent = self.peers[peer].link.send(packet);
        sent.map_err(|_| SimError::NeighbourGone)
    }
}

impl Neighbours for BorderExchange {
    fn agree(&mut self, mine: Proposal, all: &mut Vec<Proposal>) -> Result<(), SimError> {
        let (tick, ours) = (mine.tick, self.territory.terms());
        for peer in 0..self.peers.len() {
            // In the memory of a proposal of the last time.
            let mut proposal = all.pop().unwrap_or_default();
            proposal.copy_from(&mine);
            self.send(
                peer,
                PeerPacket::Proposal {
                    terms: ours,
                    proposal,
                },
            )?;
        }
        all.clear();
        all.push(mine);
        for peer in 0..self.peers.len() {
            let PeerPacket::Proposal { terms, proposal } = self.next(peer, tick)? else {
                return Err(self.out_of_turn(peer, tick));
            };
            if terms != ours {
                return Err(ExchangeError::OtherTerms {
                    node: self.nodes[self.peers[peer].node],
                    ours,
                    theirs: terms,
                }
                .into());
            }
            all.push(proposal);
        }
        // `peers` is in node order; this server's own goes to its place.
        all[..=self.me].rotate_left(1);
        Ok(())
    }

    fn exchange(&mut self, sim: &mut Simulation) -> Result<(), SimError> {
        let tick = sim.tick_number();
        let start = Instant::now();
        let Self {
            territory,
            sorted,
            packets,
            ..
        } = self;
        territory.sort(sim.world(), &self.nodes, self.me, sorted)?;
        // Everything is read before anything leaves: a hand-over moves rows.
        for (node, packet) in packets.iter_mut().enumerate() {
            sim.gather(&sorted.copied[node], &mut packet.copies)?;
            sim.gather(&sorted.handed[node], &mut packet.handed)?;
        }
        let mut sent = Traffic {
            exchanges: 1,
            ..Traffic::default()
        };
        // What left and is still near enough to matter stays, as the copies
        // of this server's own packet.
        sent.copies_held = packets[self.me].copies.len() as u64;
        for (node, packet) in packets.iter().enumerate() {
            if !packet.handed.is_empty() {
                sim.release(&packet.handed)?;
            }
            if node != self.me {
                sent.handed_out += packet.handed.len() as u64;
                sent.copies_out += packet.copies.len() as u64;
                sent.bytes_out += (packet.handed.byte_len() + packet.copies.byte_len()) as u64;
            }
        }
        for peer in 0..self.peers.len() {
            let packet = std::mem::take(&mut self.packets[self.peers[peer].node]);
            let packet = PeerPacket::Border {
                tick,
                handed: packet.handed,
                copies: packet.copies,
            };
            self.send(peer, packet)?;
        }
        sent.sending = start.elapsed();

        for peer in 0..self.peers.len() {
            let packet = self.next(peer, tick)?;
            let start = Instant::now();
            match packet {
                PeerPacket::Border {
                    tick: at,
                    handed,
                    copies,
                } if at == tick => {
                    sim.insert_batch(&handed)?;
                    sent.handed_in += handed.len() as u64;
                    sent.copies_held += copies.len() as u64;
                    self.packets[self.peers[peer].node] = Packet { handed, copies };
                }
                _ => return Err(self.out_of_turn(peer, tick)),
            }
            sent.receiving += start.elapsed();
        }
        let start = Instant::now();
        // This server's own first, then in the order of the servers.
        let own = std::iter::once(self.me);
        let nodes = own.chain(self.peers.iter().map(|peer| peer.node));
        sim.set_ghost_batches(nodes.map(|node| &self.packets[node].copies))?;
        sim.set_copy_margin(Some(self.territory.margin()));
        sent.receiving += start.elapsed();
        self.traffic.count(|t| {
            t.exchanges += sent.exchanges;
            t.handed_out += sent.handed_out;
            t.handed_in += sent.handed_in;
            t.copies_out += sent.copies_out;
            t.copies_held += sent.copies_held;
            t.bytes_out += sent.bytes_out;
            t.sending += sent.sending;
            t.receiving += sent.receiving;
        });
        Ok(())
    }

    fn share_inputs(&mut self, sim: &Simulation, inputs: &mut TickInputs) -> Result<(), SimError> {
        let tick = sim.tick_number();
        for key in inputs.keys().filter(|&key| sim.contains(key)) {
            self.territory.copy_holders(sim, key, |node| {
                if let Ok(index) = self.nodes.binary_search(&node) {
                    self.shares[index].merge_entity(inputs, key);
                }
            });
        }
        for peer in 0..self.peers.len() {
            let inputs = std::mem::take(&mut self.shares[self.peers[peer].node]);
            self.send(peer, PeerPacket::Inputs { tick, inputs })?;
        }
        for peer in 0..self.peers.len() {
            match self.next(peer, tick)? {
                // An entity has one owner, so no two packets name the same.
                PeerPacket::Inputs {
                    tick: at,
                    inputs: mut theirs,
                } if at == tick => {
                    inputs.merge(&theirs);
                    theirs.clear();
                    self.shares[self.peers[peer].node] = theirs;
                }
                _ => return Err(self.out_of_turn(peer, tick)),
            }
        }
        Ok(())
    }

    fn take_waited(&mut self) -> Duration {
        std::mem::take(&mut self.waited)
    }
}
