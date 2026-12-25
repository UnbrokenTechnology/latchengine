//! The seam between a game and the servers next to it.

use super::{InputLog, SimError, Simulation, TickInputs};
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
    pub inputs: InputLog,
}

impl Proposal {
    /// Say the same as `other`, in the memory of this one.
    pub fn copy_from(&mut self, other: &Proposal) {
        let mut inputs = std::mem::take(&mut self.inputs);
        inputs.clear();
        inputs.merge(&other.inputs);
        *self = Self {
            tick: other.tick,
            seed: other.seed,
            oldest: other.oldest,
            rerun_from: other.rerun_from,
            inputs,
        };
    }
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
    /// `all`, in an order that is the same on every server. What `all` held
    /// is of the last time, there for its memory.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, Velocity};

    #[test]
    fn a_copy_keeps_nothing_of_what_was_there() {
        let mut mine = Proposal {
            tick: 9,
            seed: 1,
            oldest: 2,
            rerun_from: Some(4),
            ..Proposal::default()
        };
        mine.inputs.at(4).set(Key(1), Velocity::new(1, 0, 0));
        let mut old = Proposal::default();
        old.inputs.at(3).set(Key(7), Velocity::new(2, 0, 0));
        old.inputs.at(4).set(Key(7), Velocity::new(3, 0, 0));
        old.copy_from(&mine);
        assert_eq!(old, mine);
    }
}
