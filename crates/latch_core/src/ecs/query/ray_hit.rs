use crate::{Key, Position};

/// Where a [`Ray`](super::Ray) first meets an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RayHit {
    pub key: Key,
    /// How far along the ray, in steps of 1 / [`Ray::STEPS`](super::Ray::STEPS)
    /// of its length. 0 if the ray starts inside.
    pub step: u32,
    /// That point, rounded down to whole units.
    pub position: Position,
}
