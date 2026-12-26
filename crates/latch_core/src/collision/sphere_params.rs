//! Constants of the sphere contact model.

use super::{BoxWalls, SleepParams};
use crate::Fraction;

/// Motion and contact model for equal spheres. All lengths are in engine units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SphereParams {
    /// Center distance below which two spheres overlap (the diameter).
    pub diameter: i32,
    /// Limits on grain centers (one radius inside the physical walls).
    pub walls: BoxWalls,
    /// Added to every awake grain's velocity each tick, in units per tick².
    pub gravity: [i16; 3],
    /// Pairs whose paths come within diameter + margin are listed as
    /// contacts; each grain's end point stays within margin / 2 of its
    /// predicted path, so no unlisted pair can touch.
    pub contact_margin: i32,
    /// Velocity factor applied once per tick to grains that touched anything.
    pub linear_damping: Fraction,
    /// Share of the tangential relative displacement removed per contact and tick.
    pub tangent_friction: Fraction,
    /// When grains fall asleep and wake.
    pub sleep: SleepParams,
}
