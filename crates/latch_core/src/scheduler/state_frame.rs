//! What a server hands to its clients after a tick.

use super::history::Frame;
use crate::events::Occurred;
use std::sync::Arc;

/// The whole owned state at one tick boundary and the events of the tick
/// before it, immutable and cheap to clone.
///
/// Its columns are those the rollback history keeps, shared, not copied. A
/// column no system wrote is the same buffer in frame after frame, so a
/// [`View`](super::View) can tell without looking at it that there is
/// nothing to do. Get one with `Game::publish`.
#[derive(Clone)]
pub struct StateFrame {
    pub(super) frame: Arc<Frame>,
    events: Arc<[Occurred]>,
}

impl StateFrame {
    pub(super) fn new(frame: Arc<Frame>, events: Vec<Occurred>) -> Self {
        Self {
            frame,
            events: events.into(),
        }
    }

    /// The next tick to run from this state: it holds the result of every
    /// tick before this one.
    pub fn tick(&self) -> u64 {
        self.frame.tick
    }

    /// Events of the last tick run, in their fixed order.
    pub fn events(&self) -> &[Occurred] {
        &self.events
    }

    pub fn entity_count(&self) -> usize {
        self.frame.archetypes.iter().map(|a| a.rows).sum()
    }

    /// Bytes of component data, shared buffers included.
    pub fn byte_len(&self) -> usize {
        self.columns().map(|bytes| bytes.len()).sum()
    }

    /// Bytes of component data this frame does not share with `other`.
    pub fn bytes_beyond(&self, other: &StateFrame) -> usize {
        self.columns()
            .filter(|bytes| !other.columns().any(|b| Arc::ptr_eq(b, bytes)))
            .map(|bytes| bytes.len())
            .sum()
    }

    fn columns(&self) -> impl Iterator<Item = &Arc<Vec<u8>>> {
        let archetypes = self.frame.archetypes.iter();
        archetypes.flat_map(|a| a.columns.iter().map(|c| &c.bytes))
    }
}
