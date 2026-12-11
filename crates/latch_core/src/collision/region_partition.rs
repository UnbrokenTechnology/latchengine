//! Sort grains into blocks and group blocks into regions, deterministically.

use super::block_grid::BlockGrid;
use super::counting_sort::counting_sort;
use super::disjoint_writer::DisjointWriter;
use super::grain_record::GrainRecord;
use super::region::Region;
use super::ResolverConfig;
use rayon::prelude::*;
use std::ops::Range;

/// Largest in-block rank table sorted by counting; bigger blocks use a
/// comparison sort per block.
const MAX_RANK_BUCKETS: usize = 1 << 16;

/// Grains in a fixed spatial order: by block (row by row), then by cell
/// inside the block, then by storage row. The order depends only on the
/// snapshot, never on threads or hash maps.
#[derive(Default)]
pub(crate) struct RegionPartition {
    grid: BlockGrid,
    scratch: Vec<GrainRecord>,
    sorted: Vec<GrainRecord>,
    ranks: Vec<u32>,
    block_start: Vec<usize>,
    regions: Vec<Region>,
    slot_of_row: Vec<u32>,
}

impl RegionPartition {
    /// Rebuild from `records` (indexed by storage row; must not be empty).
    pub fn rebuild(&mut self, records: &[GrainRecord], config: &ResolverConfig) {
        debug_assert!(!records.is_empty());
        self.grid = Self::fit_grid(records, config.block_shift);
        self.sort_records(records);
        self.build_regions(config.target_region_grains.max(1), config.max_region_blocks.max(1));
        self.build_slots();
    }

    #[inline]
    pub fn grid(&self) -> &BlockGrid {
        &self.grid
    }

    #[inline]
    pub fn sorted(&self) -> &[GrainRecord] {
        &self.sorted
    }

    #[inline]
    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Position in `sorted()` of each storage row.
    #[inline]
    pub fn slot_of_row(&self) -> &[u32] {
        &self.slot_of_row
    }

    /// In-block cell rank of the grain at sorted position `k`.
    #[inline]
    pub fn rank_at(&self, k: usize) -> usize {
        self.ranks[k] as usize
    }

    /// Sorted positions of the grains of block `(bx, by)` whose in-block cell
    /// rank is in `rank_lo..rank_hi`; empty outside the grid.
    pub fn cell_run(&self, bx: i64, by: i64, rank_lo: usize, rank_hi: usize) -> Range<usize> {
        let (bxs, bys) = (self.grid.blocks_x() as i64, self.grid.blocks_y() as i64);
        if bx < 0 || by < 0 || bx >= bxs || by >= bys {
            return 0..0;
        }
        let block = (by * bxs + bx) as usize;
        let base = self.block_start[block];
        let ranks = &self.ranks[base..self.block_start[block + 1]];
        let lo = ranks.partition_point(|&r| (r as usize) < rank_lo);
        let hi = ranks.partition_point(|&r| (r as usize) < rank_hi);
        base + lo..base + hi
    }

    fn fit_grid(records: &[GrainRecord], block_shift: u32) -> BlockGrid {
        let (min_cell, max_cell) = records
            .par_iter()
            .map(|r| (r.cell, r.cell))
            .reduce(
                || ([i32::MAX; 2], [i32::MIN; 2]),
                |(lo_a, hi_a), (lo_b, hi_b)| {
                    (
                        [lo_a[0].min(lo_b[0]), lo_a[1].min(lo_b[1])],
                        [hi_a[0].max(hi_b[0]), hi_a[1].max(hi_b[1])],
                    )
                },
            );
        let max_blocks = (records.len() / 16).max(4_096);
        BlockGrid::fit(min_cell, max_cell, block_shift, max_blocks)
    }

    fn sort_records(&mut self, records: &[GrainRecord]) {
        let grid = self.grid;
        let side = grid.side();
        if side * side <= MAX_RANK_BUCKETS {
            // Two stable passes (least significant key first): cell rank, then block.
            counting_sort(records, &mut self.scratch, side * side, |r| grid.rank_of(r.cell));
            self.block_start =
                counting_sort(&self.scratch, &mut self.sorted, grid.block_count(), |r| {
                    grid.block_of(r.cell)
                });
        } else {
            self.block_start =
                counting_sort(records, &mut self.sorted, grid.block_count(), |r| grid.block_of(r.cell));
            let mut rest = self.sorted.as_mut_slice();
            let mut blocks = Vec::with_capacity(grid.block_count());
            for w in self.block_start.windows(2) {
                let (block, tail) = rest.split_at_mut(w[1] - w[0]);
                blocks.push(block);
                rest = tail;
            }
            blocks
                .into_par_iter()
                .for_each(|block| block.sort_unstable_by_key(|r| (grid.rank_of(r.cell), r.row)));
        }
        self.ranks.resize(self.sorted.len(), 0);
        self.ranks
            .par_iter_mut()
            .zip(self.sorted.par_iter())
            .for_each(|(rank, r)| *rank = grid.rank_of(r.cell) as u32);
    }

    /// Walk block rows left to right; a region takes adjacent blocks of one
    /// row until it holds `target` grains or spans `max_blocks` blocks.
    /// Empty blocks start no region.
    fn build_regions(&mut self, target: usize, max_blocks: usize) {
        self.regions.clear();
        let (bxs, bys) = (self.grid.blocks_x(), self.grid.blocks_y());
        let starts = &self.block_start;
        let grains_in = |row: usize, bx0: usize, bx1: usize| starts[row + bx1] - starts[row + bx0];
        for by in 0..bys {
            let row = by * bxs;
            let mut bx = 0;
            while bx < bxs {
                if grains_in(row, bx, bx + 1) == 0 {
                    bx += 1;
                    continue;
                }
                let mut bx1 = bx + 1;
                while bx1 < bxs && bx1 - bx < max_blocks && grains_in(row, bx, bx1) < target {
                    bx1 += 1;
                }
                while grains_in(row, bx1 - 1, bx1) == 0 {
                    bx1 -= 1;
                }
                self.regions.push(Region {
                    by: by as u32,
                    bx0: bx as u32,
                    bx1: bx1 as u32,
                    start: starts[row + bx],
                    end: starts[row + bx1],
                });
                bx = bx1;
            }
        }
    }

    fn build_slots(&mut self) {
        // Every slot is overwritten below; only a length change needs filling.
        self.slot_of_row.resize(self.sorted.len(), 0);
        let slots = DisjointWriter::new(self.slot_of_row.as_mut_slice());
        self.sorted.par_iter().enumerate().for_each(|(slot, record)| {
            // SAFETY: every storage row appears exactly once in `sorted`.
            unsafe { slots.write(record.row as usize, slot as u32) };
        });
    }
}
