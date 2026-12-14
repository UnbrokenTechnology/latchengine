//! Client-only clock shared by pose events and cue consumers.
use latch_core::{scheduler::Simulation, time::TICK_DURATION};

/// Cover a complete short rollback, including the 170-tick stair trace.
const ROLLBACK_TICKS: u64 = 3000 / TICK_DURATION.as_millis() as u64;

#[derive(Default)]
pub struct PresentationHistory {
    world: Option<(u64, u64)>,
    through: u64,
}
#[derive(PartialEq, Eq)]
pub enum Sample {
    Fresh,
    Forward,
    Replay,
}
impl PresentationHistory {
    /// Compare completed tick counts, including the restored sample itself.
    /// A different game or a distant seek starts an independent playthrough.
    pub fn observe(&mut self, state: &Simulation) -> Sample {
        let world = state.local_world_id();
        let tick = state.tick_number();
        let previous = self.world.replace(world);
        if previous.is_none_or(|old| {
            old.0 != world.0 || (old != world && self.through.abs_diff(tick) > ROLLBACK_TICKS)
        }) {
            self.through = tick;
            Sample::Fresh
        } else if tick <= self.through {
            Sample::Replay
        } else {
            self.through = tick;
            Sample::Forward
        }
    }
    pub fn latest_tick(&self) -> u64 {
        self.through.saturating_sub(1)
    }
}
