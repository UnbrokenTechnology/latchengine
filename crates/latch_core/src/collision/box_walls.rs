//! The box grains are kept in: hard limits on centre positions.

/// Smallest and largest allowed grain centre per axis (x, y, z), in units.
/// `min[1]` is the floor; a side with no wall uses `i32::MIN` / `i32::MAX`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxWalls {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl BoxWalls {
    /// No walls at all.
    pub const OPEN: Self = Self { min: [i32::MIN; 3], max: [i32::MAX; 3] };

    /// True when `pos` is inside on every axis.
    #[inline]
    pub fn contains(&self, pos: [i32; 3]) -> bool {
        (0..3).all(|a| pos[a] >= self.min[a] && pos[a] <= self.max[a])
    }
}
