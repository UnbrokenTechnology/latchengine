//! One grain as the partition sorts it.

use super::GrainMotion;

/// A grain's snapshot state, grid cell and storage row.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GrainRecord {
    pub motion: GrainMotion,
    /// Absolute grid cell (`floor(pos / cell_size)` per axis).
    pub cell: [i32; 3],
    /// Row in the archetype storage.
    pub row: u32,
    /// Tie-break sign for axis-aligned contacts: -1 for even entity ids, +1 for odd.
    pub jitter_sign: i8,
}
