//! Constants of the disc contact model.

/// Contact model for equal discs. All lengths are in engine units.
#[derive(Clone, Copy, Debug)]
pub struct DiscParams {
    /// Centre distance below which two discs overlap (the diameter).
    pub diameter: i32,
    /// Smallest and largest allowed centre x.
    pub min_x: i32,
    pub max_x: i32,
    /// Smallest allowed centre y.
    pub floor_y: i32,
    /// Velocity factor applied after each grain update.
    pub linear_damping: f32,
    /// Share of the tangential velocity removed per contact.
    pub tangent_friction: f32,
    /// A contact normal closer than this to an axis gets a sideways nudge.
    pub axis_jitter_epsilon: f32,
    /// Size of that nudge, in units.
    pub axis_jitter_push: f32,
}
