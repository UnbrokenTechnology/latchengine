//! A link that keeps two spheres at a fixed distance.

use crate::define_component;
use crate::scheduler::Key;

/// Component id reserved for [`DistanceLink`], next to `SphereBody`'s.
pub const DISTANCE_LINK_COMPONENT_ID: u32 = 0x7FFF_0002;

/// Keeps the centres of the spheres `a` and `b` `length` apart, like a
/// weightless rod with a ball joint at each end. Linked spheres do not
/// collide with each other. Needs `ResolverConfig::order_free`.
///
/// A relation is an entity of its own: give this component to an entity
/// that has a `Key` and no position. It has no changing state, so no server
/// needs to own the solving of it; every server that holds both spheres and
/// the link solves it. A link to a sphere that is not there does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct DistanceLink {
    pub a: Key,
    pub b: Key,
    /// Centre to centre, in engine units.
    pub length: u32,
    /// Always 0; keeps the component free of padding bytes.
    pub reserved: u32,
}
define_component!(DistanceLink { a, b, length, reserved }, DISTANCE_LINK_COMPONENT_ID, "latch.DistanceLink");

impl DistanceLink {
    pub fn new(a: Key, b: Key, length: u32) -> Self {
        Self { a, b, length, reserved: 0 }
    }
}
