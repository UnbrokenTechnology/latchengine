use crate::collision::SphereBody;
use crate::ecs::Component;
use crate::Body;

/// A component that says how big its entity is, for [`Bvh`](super::Bvh).
pub trait Extent: Component {
    /// Radius, and half the length of the straight part of an upright
    /// capsule (0 for a ball).
    fn radius_and_half_segment(&self) -> (i32, i32);
}

impl Extent for Body {
    fn radius_and_half_segment(&self) -> (i32, i32) {
        self.collider()
    }
}

impl Extent for SphereBody {
    fn radius_and_half_segment(&self) -> (i32, i32) {
        // Whole units: an odd diameter loses 5 micrometres.
        (self.diameter / 2, 0)
    }
}
