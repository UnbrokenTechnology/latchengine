//! Latch Engine Core
//!
//! Contains the fundamental simulation systems:
//! - Entity Component System (ECS)
//! - Job scheduler
//! - Deterministic time and math
//! - Memory management

pub mod character;
pub mod collision;
pub mod ecs;
pub mod events;
pub mod feedback;
mod fine;
mod fixed;
mod fraction;
pub use fraction::Fraction;
pub mod game;
pub use game::{Game, Position, Velocity};
pub use scheduler::Key;
pub mod level;
mod level_system;
pub use level::{Body, Ground, LevelBox};
pub mod math;
pub mod memory;
pub mod pool;
pub mod scheduler;
pub mod time;
pub mod units;

// Re-export metrics from latch_metrics for convenience
#[cfg(feature = "metrics")]
pub use latch_metrics as metrics;

pub use glam;

/// Engine version
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}
