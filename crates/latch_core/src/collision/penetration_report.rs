//! Overlap left in a world.

/// Overlap between spheres, from [`super::measure_penetration`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PenetrationReport {
    /// Pairs whose centres are closer than one diameter.
    pub overlapping_pairs: u64,
    /// Sum over those pairs of `diameter - distance`, in units.
    pub total: f64,
    /// Largest single overlap, in units.
    pub max: f64,
}
