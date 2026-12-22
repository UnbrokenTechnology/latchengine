//! The exchange between the servers of one world (`docs/border-exchange.md`).

use crate::territory::{ExchangeError, Territory};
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
    fn agree(&mut self, mine: Proposal) -> Result<Vec<Proposal>, SimError> {
        let (tick, ours) = (mine.tick, self.territory.terms());
        for peer in 0..self.peers.len() {
            let proposal = mine.clone();
            self.send(
                peer,
                PeerPacket::Proposal {
                    terms: ours,
                    proposal,
                },
            )?;
        }
        let mut all = vec![mine];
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
        Ok(all)
    }

    fn exchange(&mut self, sim: &mut Simulation) -> Result<(), SimError> {
        let tick = sim.tick_number();
        let start = Instant::now();
        let sorted = self.territory.sort(sim.world(), &self.nodes, self.me)?;
        // Everything is read before anything leaves: a hand-over moves rows.
        let mut copies = gather(sim, &sorted.copied)?;
        let handed = gather(sim, &sorted.handed)?;
        for batch in handed.iter().filter(|batch| !batch.is_empty()) {
            sim.release(batch)?;
        }
        // What left and is still near enough to matter here.
        let mut held = vec![std::mem::take(&mut copies[self.me])];
        let count = |batches: &[EntityBatch]| batches.iter().map(|b| b.len() as u64).sum::<u64>();
        let bytes = copies.iter().chain(&handed).map(|b| b.byte_len() as u64);
        let mut sent = Traffic {
            exchanges: 1,
            handed_out: count(&handed),
            copies_out: count(&copies),
            bytes_out: bytes.sum(),
            ..Traffic::default()
        };
        let mut packets: Vec<_> = handed.into_iter().zip(copies).map(Some).collect();
        for peer in 0..self.peers.len() {
            let packet = packets[self.peers[peer].node].take();
            let (handed, copies) = packet.expect("one packet per server");
            let packet = PeerPacket::Border {
                tick,
                handed,
                copies,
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
                    held.push(copies);
                }
                _ => return Err(self.out_of_turn(peer, tick)),
            }
            sent.receiving += start.elapsed();
        }
        let start = Instant::now();
        sim.set_ghost_batches(&held)?;
        sim.set_copy_margin(Some(self.territory.margin()));
        sent.receiving += start.elapsed();
        sent.copies_held = count(&held);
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
        let mut shares = vec![TickInputs::new(); self.nodes.len()];
        for key in inputs.keys().filter(|&key| sim.contains(key)) {
            self.territory.copy_holders(sim, key, |node| {
                if let Ok(index) = self.nodes.binary_search(&node) {
                    shares[index].merge_entity(inputs, key);
                }
            });
        }
        for peer in 0..self.peers.len() {
            let inputs = std::mem::take(&mut shares[self.peers[peer].node]);
            self.send(peer, PeerPacket::Inputs { tick, inputs })?;
        }
        for peer in 0..self.peers.len() {
            match self.next(peer, tick)? {
                // An entity has one owner, so no two packets name the same.
                PeerPacket::Inputs {
                    tick: at,
                    inputs: theirs,
                } if at == tick => inputs.merge(&theirs),
                _ => return Err(self.out_of_turn(peer, tick)),
            }
        }
        Ok(())
    }

    fn take_waited(&mut self) -> Duration {
        std::mem::take(&mut self.waited)
    }
}

fn gather(sim: &Simulation, rows: &[crate::territory::Rows]) -> Result<Vec<EntityBatch>, SimError> {
    rows.iter().map(|rows| sim.gather(rows)).collect()
}
