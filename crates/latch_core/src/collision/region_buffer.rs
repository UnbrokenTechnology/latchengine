//! The small buffer one worker solves a region in.

use super::grain_record::GrainRecord;
use super::region::Region;
use super::region_partition::RegionPartition;
use super::{resolve_grain, DiscParams, GrainMotion};

/// Owned grains (local indices `0..own`) followed by halo grains: copies,
/// read once from the snapshot, solved in place, written out once.
///
/// For a 1,000-grain region with ~150 halo grains and ~3 contacts per grain
/// this is about 50 KB, which stays in L1/L2 while the region iterates.
#[derive(Default)]
pub(crate) struct RegionBuffer {
    own: usize,
    pos: Vec<[i32; 2]>,
    vel: Vec<[i16; 2]>,
    jitter: Vec<f32>,
    rows: Vec<u32>,
    window_cell: Vec<u64>,
    window_width: u64,
    window_cells: u64,
    /// Dense mode: grains of window cell `c` are `cell_items[cell_start[c]..cell_start[c + 1]]`.
    dense: bool,
    cell_start: Vec<u32>,
    /// Local indices grouped by window cell, ascending within a cell.
    cell_items: Vec<u32>,
    /// Sparse mode: the window cell of each `cell_items` entry (sorted).
    item_cells: Vec<u64>,
    cursor: Vec<u32>,
    nbr_start: Vec<u32>,
    nbrs: Vec<u32>,
}

impl RegionBuffer {
    /// Copy the region's grains and its halo: grains of other blocks in the
    /// ring of cells around the region. Returns the halo size.
    pub fn load(&mut self, partition: &RegionPartition, region: &Region) -> usize {
        self.clear();
        let side = partition.grid().side();
        let (bx0, bx1, by) = (region.bx0 as i64, region.bx1 as i64, region.by as i64);
        let window_x0 = bx0 * side as i64 - 1;
        let window_y0 = by * side as i64 - 1;
        self.window_width = u64::from(region.bx1 - region.bx0) * side as u64 + 2;
        self.window_cells = self.window_width * (side as u64 + 2);

        let sorted = partition.sorted();
        let origin = [window_x0, window_y0];
        for record in &sorted[region.start..region.end] {
            self.push_grain(partition, record, origin, true);
        }
        self.own = region.len();

        let top = (side - 1) * side;
        for bx in bx0 - 1..=bx1 {
            let (lo, hi) = Self::ring_columns(bx, bx0, bx1, side);
            self.push_run(partition, bx, by - 1, top + lo, top + hi, origin);
        }
        self.push_column(partition, bx0 - 1, by, side - 1, origin);
        self.push_column(partition, bx1, by, 0, origin);
        for bx in bx0 - 1..=bx1 {
            let (lo, hi) = Self::ring_columns(bx, bx0, bx1, side);
            self.push_run(partition, bx, by + 1, lo, hi, origin);
        }
        self.pos.len() - self.own
    }

    /// Build every owned grain's neighbour list (centre distance ≤
    /// `diameter`) from a local grid over the window. Returns the number of
    /// distinct pairs this region is responsible for counting: owned-owned
    /// pairs once, owned-halo pairs only when the owned grain has the lower
    /// storage row, so the sum over regions counts each pair once.
    pub fn build_contacts(&mut self, diameter: i32) -> u64 {
        self.bin_into_cells();
        let reach_sq = i64::from(diameter) * i64::from(diameter);
        let width = self.window_width;
        let mut pairs = 0u64;
        self.nbr_start.push(0);
        for i in 0..self.own {
            // Owned grains never sit in the ring, so all 9 cells are in the window.
            let cell = self.window_cell[i];
            for row_start in [cell - width, cell, cell + width] {
                for c in row_start - 1..=row_start + 1 {
                    let items = self.cell_range(c);
                    for &j in &self.cell_items[items] {
                        let j_us = j as usize;
                        if j_us == i || !self.within(i, j_us, reach_sq) {
                            continue;
                        }
                        self.nbrs.push(j);
                        let counted_here = if j_us < self.own {
                            j_us > i
                        } else {
                            self.rows[i] < self.rows[j_us]
                        };
                        pairs += u64::from(counted_here);
                    }
                }
            }
            let list_start = *self.nbr_start.last().unwrap() as usize;
            let rows = &self.rows;
            self.nbrs[list_start..].sort_unstable_by_key(|&j| (scramble(rows[j as usize]), j));
            self.nbr_start.push(self.nbrs.len() as u32);
        }
        pairs
    }

    /// `iterations` Gauss-Seidel sweeps over the owned grains. Halo grains
    /// stay at their snapshot positions.
    ///
    /// The kernel moves one grain per contact in turn, so the order matters:
    /// a fixed spatial order (left neighbour before right, bottom grain before
    /// top) makes every grain drift the same way. Sweeps therefore alternate
    /// direction (symmetric Gauss-Seidel: even sweeps run grains and their
    /// neighbour lists forward, odd sweeps backward), and neighbour lists are
    /// ordered by a hash of the neighbour's row instead of by position.
    pub fn solve(&mut self, params: &DiscParams, iterations: usize) {
        for sweep in 0..iterations {
            let backward = sweep % 2 == 1;
            for k in 0..self.own {
                let i = if backward { self.own - 1 - k } else { k };
                let list = &self.nbrs[self.nbr_start[i] as usize..self.nbr_start[i + 1] as usize];
                let pos = &self.pos;
                let motion = GrainMotion {
                    pos: pos[i],
                    vel: self.vel[i],
                };
                let neighbour = |&j: &u32| pos[j as usize];
                let solved = if backward {
                    resolve_grain(params, motion, self.jitter[i], list.iter().rev().map(neighbour))
                } else {
                    resolve_grain(params, motion, self.jitter[i], list.iter().map(neighbour))
                };
                self.pos[i] = solved.pos;
                self.vel[i] = solved.vel;
            }
        }
    }

    /// Write the owned grains to `out` (same order as the region's grains).
    pub fn store(&self, out: &mut [GrainMotion]) {
        debug_assert_eq!(out.len(), self.own);
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = GrainMotion {
                pos: self.pos[i],
                vel: self.vel[i],
            };
        }
    }

    fn clear(&mut self) {
        self.own = 0;
        self.pos.clear();
        self.vel.clear();
        self.jitter.clear();
        self.rows.clear();
        self.window_cell.clear();
        self.nbr_start.clear();
        self.nbrs.clear();
    }

    /// Cell columns of block `bx` that touch the window in a ring row.
    fn ring_columns(bx: i64, bx0: i64, bx1: i64, side: usize) -> (usize, usize) {
        if bx == bx0 - 1 {
            (side - 1, side)
        } else if bx == bx1 {
            (0, 1)
        } else {
            (0, side)
        }
    }

    fn push_run(
        &mut self,
        partition: &RegionPartition,
        bx: i64,
        by: i64,
        rank_lo: usize,
        rank_hi: usize,
        origin: [i64; 2],
    ) {
        let sorted = partition.sorted();
        for record in &sorted[partition.cell_run(bx, by, rank_lo, rank_hi)] {
            self.push_grain(partition, record, origin, false);
        }
    }

    /// Grains of block `(bx, by)` in cell column `lx` (a scan of the block,
    /// in rank order, so it costs the same for any block side).
    fn push_column(&mut self, partition: &RegionPartition, bx: i64, by: i64, lx: usize, origin: [i64; 2]) {
        let side = partition.grid().side();
        let sorted = partition.sorted();
        for k in partition.cell_run(bx, by, 0, side * side) {
            if partition.rank_at(k) & (side - 1) == lx {
                self.push_grain(partition, &sorted[k], origin, false);
            }
        }
    }

    fn push_grain(&mut self, partition: &RegionPartition, record: &GrainRecord, origin: [i64; 2], owned: bool) {
        let [rx, ry] = partition.grid().relative(record.cell);
        let (wx, wy) = ((rx - origin[0]) as u64, (ry - origin[1]) as u64);
        debug_assert!(wx < self.window_width && wy * self.window_width < self.window_cells);
        self.window_cell.push(wy * self.window_width + wx);
        self.pos.push(record.motion.pos);
        self.rows.push(record.row);
        if owned {
            self.vel.push(record.motion.vel);
            self.jitter.push(f32::from(record.jitter_sign));
        }
    }

    /// Group local indices by window cell, ascending within each cell: a
    /// counting sort over the window when its cell table is small, else a
    /// sort of (cell, index) pairs (very sparse worlds make blocks, and so
    /// windows, large).
    fn bin_into_cells(&mut self) {
        let grains = self.window_cell.len() as u64;
        self.dense = self.window_cells <= 4 * grains + DENSE_WINDOW_CELLS;
        self.cell_items.clear();
        self.item_cells.clear();
        if !self.dense {
            let mut pairs: Vec<(u64, u32)> =
                self.window_cell.iter().enumerate().map(|(i, &c)| (c, i as u32)).collect();
            pairs.sort_unstable();
            self.item_cells.extend(pairs.iter().map(|p| p.0));
            self.cell_items.extend(pairs.iter().map(|p| p.1));
            return;
        }
        let cells = self.window_cells as usize;
        self.cell_start.clear();
        self.cell_start.resize(cells + 1, 0);
        for &cell in &self.window_cell {
            self.cell_start[cell as usize + 1] += 1;
        }
        for c in 0..cells {
            self.cell_start[c + 1] += self.cell_start[c];
        }
        self.cell_items.resize(self.window_cell.len(), 0);
        self.cursor.clear();
        self.cursor.extend_from_slice(&self.cell_start);
        for (local, &cell) in self.window_cell.iter().enumerate() {
            let slot = &mut self.cursor[cell as usize];
            self.cell_items[*slot as usize] = local as u32;
            *slot += 1;
        }
    }

    /// Positions in `cell_items` of the grains in window cell `cell`.
    #[inline]
    fn cell_range(&self, cell: u64) -> std::ops::Range<usize> {
        if self.dense {
            self.cell_start[cell as usize] as usize..self.cell_start[cell as usize + 1] as usize
        } else {
            let lo = self.item_cells.partition_point(|&c| c < cell);
            let hi = self.item_cells.partition_point(|&c| c <= cell);
            lo..hi
        }
    }

    #[inline]
    fn within(&self, i: usize, j: usize, reach_sq: i64) -> bool {
        let dx = i64::from(self.pos[i][0]) - i64::from(self.pos[j][0]);
        let dy = i64::from(self.pos[i][1]) - i64::from(self.pos[j][1]);
        dx * dx + dy * dy <= reach_sq
    }
}

/// Window tables up to this many cells (plus 4 per grain) are binned densely.
const DENSE_WINDOW_CELLS: u64 = 1 << 14;

/// Fixed pseudo-random key of a storage row (an odd-multiplier hash), so
/// neighbour order carries no direction.
#[inline]
fn scramble(row: u32) -> u32 {
    row.wrapping_mul(0x9E37_79B9).rotate_right(13)
}
