//! A client's read-only copy of the state a server published.

use super::history::Frame;
use super::{Schedule, SimError, Simulation, StateFrame};
use std::sync::Arc;

/// The state a client shows. It is read like any [`Simulation`], has no
/// systems and never ticks: the only way to change it is [`show`](Self::show).
///
/// Showing the next frame writes only the columns the server wrote since
/// the frame shown before. An entity is followed by its `Key`: it keeps its
/// local handle for as long as frames hold the key, also when its row moves
/// or the server went back and ran ticks again. (An entity despawned and
/// spawned again under the same key between two frames shown therefore
/// counts as the same one.)
pub struct View {
    state: Simulation,
    shown: Option<Arc<Frame>>,
}

impl Default for View {
    fn default() -> Self {
        Self::new()
    }
}

impl View {
    /// Empty until the first frame.
    pub fn new() -> Self {
        let nothing = Schedule::build(Vec::new()).expect("a schedule without systems");
        Self {
            state: Simulation::new(nothing, 0),
            shown: None,
        }
    }

    pub fn state(&self) -> &Simulation {
        &self.state
    }

    /// The tick of the frame shown, if there was one.
    pub fn tick(&self) -> Option<u64> {
        self.shown.as_ref().map(|frame| frame.tick)
    }

    /// Show this frame, whichever one was shown before. A frame that does
    /// not fit the registered components is refused and changes nothing.
    pub fn show(&mut self, frame: &StateFrame) -> Result<(), SimError> {
        let events = frame.events().to_vec();
        self.state
            .show(&frame.frame, self.shown.as_deref(), events)?;
        self.shown = Some(frame.frame.clone());
        Ok(())
    }
}
