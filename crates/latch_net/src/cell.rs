//! The grid of cells the world is split into.
//!
//! Cells are squares on the ground plane (x and z; y is up) and reach over
//! the whole height. All of it is integer arithmetic: every server puts
//! every position in the same cell.

use crate::CellId;
use latch_core::units::UNITS_PER_METRE;

/// Side of a cell unless the game says otherwise.
pub const CELL_METRES: i32 = 192;

impl CellId {
    /// The cell in column `x` and row `z`. Cell (0, 0) starts at the origin.
    pub const fn at(x: i32, z: i32) -> Self {
        Self((z as u32 as u64) << 32 | x as u32 as u64)
    }
    pub const fn x(self) -> i32 {
        self.0 as u32 as i32
    }
    pub const fn z(self) -> i32 {
        (self.0 >> 32) as u32 as i32
    }
}

/// The size of the cells. The same on every server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellGrid {
    side: i32,
}

impl Default for CellGrid {
    fn default() -> Self {
        Self::units(CELL_METRES * UNITS_PER_METRE)
    }
}

impl CellGrid {
    /// Cells of `side` engine units (10 µm), at least one.
    pub const fn units(side: i32) -> Self {
        Self {
            side: if side < 1 { 1 } else { side },
        }
    }

    pub const fn side(&self) -> i32 {
        self.side
    }

    /// A position on a border belongs to the cell with the larger number.
    pub const fn cell_of(&self, x: i32, z: i32) -> CellId {
        CellId::at(x.div_euclid(self.side), z.div_euclid(self.side))
    }

    /// The positions of a cell along x and z: from the first number up to,
    /// not including, the second.
    pub(crate) fn span(&self, cell: CellId) -> [(i64, i64); 2] {
        [cell.x(), cell.z()].map(|n| {
            let start = i64::from(n) * i64::from(self.side);
            (start, start + i64::from(self.side))
        })
    }
}
