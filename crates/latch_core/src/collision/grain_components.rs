//! How a game's own components map onto the resolver's grain state.

use super::GrainMotion;
use crate::ecs::Component;

/// Names the position and velocity components the resolver works on and
/// converts them to and from [`GrainMotion`].
pub trait GrainComponents {
    type Position: Component + Copy;
    type Velocity: Component + Copy;

    fn load(position: Self::Position, velocity: Self::Velocity) -> GrainMotion;
    fn store(motion: GrainMotion) -> (Self::Position, Self::Velocity);
}
