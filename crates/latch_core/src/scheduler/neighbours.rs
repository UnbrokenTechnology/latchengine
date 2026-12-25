//! The seam between a game and the servers next to it.

use super::{SimError, Simulation, TickInputs};
use std::collections::BTreeMap;
use std::time::Duration;

/// What one server has to say before a new tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proposal {
    /// The new tick, the seed and the oldest tick this server can go back
    /// to. All servers must say the same, or they are not one world.
    pub tick: u64,
    pub seed: u64,
    pub oldest: u64,
    /// Go back to this tick first, because an input came late here.
    pub rerun_from: Option<u64>,
    /// Inputs given to this server since the last proposal, by tick.
    pub inputs: BTreeMap<u64, TickInputs>,
}

/// The other servers of one world, as a [`Game`](crate::Game) sees them.
/// `latch_net::exchange::BorderExchange` implements it.
///
/// The game calls `agree` once per new tick and then, for that tick and for
/// each tick run again before it, `exchange`, `share_inputs` and the tick.
/// Every server makes the same calls in the same order, so an
/// implementation may wait in each for what the others send.
pub trait Neighbours: Send {
    /// Tell every server `mine` and put all proposals, `mine` included, into
    /// the empty `all`, in an order that is the same on every server.
    fn agree(&mut self, mine: Proposal, all: &mut Vec<Proposal>) -> Result<(), SimError>;

    /// At the boundary before `sim`'s next tick: hand over what another
    /// server owns now, take what comes in, and replace the border copies.
    fn exchange(&mut self, sim: &mut Simulation) -> Result<(), SimError>;

    /// `inputs` are those this server found for the entities it owns. Send
    /// on what others hold copies of, and add what they send for the copies
    /// held here.
    fn share_inputs(&mut self, sim: &Simulation, inputs: &mut TickInputs) -> Result<(), SimError>;

    /// Time spent waiting for other servers since the last call: it is not
    /// a cost of this server's tick.
    fn take_waited(&mut self) -> Duration {
        Duration::ZERO
    }
}
