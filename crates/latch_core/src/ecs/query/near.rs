use crate::{Key, Position};

/// An entity found near a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Near {
    pub key: Key,
    /// Its center.
    pub position: Position,
    /// From the point to its center, in engine units, squared.
    pub distance_squared: u128,
}
