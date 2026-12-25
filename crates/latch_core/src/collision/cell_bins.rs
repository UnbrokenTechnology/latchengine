//! Local indices of a region's grains grouped by window cell.

use super::parts::{match_room, Scratch};
use std::ops::Range;

/// Window tables up to this many cells (plus 4 per grain) are binned densely.
const DENSE_WINDOW_CELLS: u64 = 1 << 15;

/// Grains of window cell `c`, ascending by local index. Dense mode keeps a
/// start table over every window cell; sparse mode (very large windows, as
/// in sparse worlds) keeps the items sorted by cell and searches them.
#[derive(Default)]
pub(crate) struct CellBins {
    dense: bool,
    cell_start: Vec<u32>,
    /// Local indices grouped by window cell, ascending within a cell.
    cell_items: Vec<u32>,
    /// Sparse mode: the window cell of each `cell_items` entry (sorted).
    item_cells: Vec<u64>,
    cursor: Vec<u32>,
    pairs: Vec<(u64, u32)>,
}

impl Scratch for CellBins {
    fn match_room(&mut self, other: &Self) {
        let Self { dense: _, cell_start, cell_items, item_cells, cursor, pairs } = self;
        match_room(cell_start, &other.cell_start);
        match_room(cell_items, &other.cell_items);
        match_room(item_cells, &other.item_cells);
        match_room(cursor, &other.cursor);
        match_room(pairs, &other.pairs);
    }
}

impl CellBins {
    /// Bin local index `i` into `cell_of[i]`, for a window of `window_cells` cells.
    pub fn bin(&mut self, cell_of: &[u64], window_cells: u64) {
        let grains = cell_of.len() as u64;
        self.dense = window_cells <= 4 * grains + DENSE_WINDOW_CELLS;
        self.cell_items.clear();
        self.item_cells.clear();
        if !self.dense {
            self.pairs.clear();
            self.pairs.extend(cell_of.iter().enumerate().map(|(i, &c)| (c, i as u32)));
            self.pairs.sort_unstable();
            self.item_cells.extend(self.pairs.iter().map(|p| p.0));
            self.cell_items.extend(self.pairs.iter().map(|p| p.1));
            return;
        }
        let cells = window_cells as usize;
        self.cell_start.clear();
        self.cell_start.resize(cells + 1, 0);
        for &cell in cell_of {
            self.cell_start[cell as usize + 1] += 1;
        }
        for c in 0..cells {
            self.cell_start[c + 1] += self.cell_start[c];
        }
        self.cell_items.resize(cell_of.len(), 0);
        self.cursor.clear();
        self.cursor.extend_from_slice(&self.cell_start);
        for (local, &cell) in cell_of.iter().enumerate() {
            let slot = &mut self.cursor[cell as usize];
            self.cell_items[*slot as usize] = local as u32;
            *slot += 1;
        }
    }

    /// Local indices of the grains in window cells `first..=last` (cells
    /// with consecutive indices, such as a run along x).
    #[inline]
    pub fn cells(&self, first: u64, last: u64) -> &[u32] {
        &self.cell_items[self.item_range(first, last)]
    }

    #[inline]
    fn item_range(&self, first: u64, last: u64) -> Range<usize> {
        if self.dense {
            self.cell_start[first as usize] as usize..self.cell_start[last as usize + 1] as usize
        } else {
            let lo = self.item_cells.partition_point(|&c| c < first);
            let hi = self.item_cells.partition_point(|&c| c <= last);
            lo..hi
        }
    }
}
