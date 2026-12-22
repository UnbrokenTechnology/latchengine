use crate::{Key, Position};

/// An entity found near a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Near {
    pub key: Key,
    /// Its centre.
    pub position: Position,
    /// From the point to its centre, in engine units, squared.
    pub distance_squared: u128,
}
