//! Size and mass of one sphere.

use crate::define_component;

/// Component id reserved for [`SphereBody`], next to `Key`'s.
pub const SPHERE_BODY_COMPONENT_ID: u32 = 0x7FFF_0001;

/// How big and how heavy a sphere is. Optional: a sphere without it has
/// `SphereParams::diameter` and mass 1. Needs `ResolverConfig::order_free`.
///
/// Only the ratios of masses matter, so any unit does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct SphereBody {
    /// In engine units, at least 1.
    pub diameter: i32,
    /// At least 1, or [`IMMOVABLE`](Self::IMMOVABLE).
    pub mass: u32,
}
define_component!(
    SphereBody { diameter, mass },
    SPHERE_BODY_COMPONENT_ID,
    "latch.SphereBody"
);

impl SphereBody {
    /// Infinite mass: nothing pushes the body and gravity does not pull it.
    /// It moves by its own velocity only, through walls if told to.
    pub const IMMOVABLE: u32 = u32::MAX;
}
