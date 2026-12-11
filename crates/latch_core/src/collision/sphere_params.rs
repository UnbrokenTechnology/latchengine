//! Constants of the sphere contact model.

use super::BoxWalls;

/// Contact model for equal spheres. All lengths are in engine units.
#[derive(Clone, Copy, Debug)]
pub struct SphereParams {
    /// Centre distance below which two spheres overlap (the diameter).
    pub diameter: i32,
    /// Limits on grain centres (one radius inside the physical walls).
    pub walls: BoxWalls,
    /// Velocity factor applied after each grain update.
    pub linear_damping: f32,
    /// Share of the tangential velocity removed per contact.
    pub tangent_friction: f32,
    /// A contact normal closer than this to an axis gets a sideways nudge.
    pub axis_jitter_epsilon: f32,
    /// Size of that nudge, in units.
    pub axis_jitter_push: f32,
}
