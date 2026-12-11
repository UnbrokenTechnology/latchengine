//! The small buffer one worker solves a region in.

use super::cell_bins::CellBins;
use super::grain_record::GrainRecord;
use super::region::Region;
use super::region_partition::RegionPartition;
use super::region_window::RegionWindow;
use super::window_gather::gather_halo;
use super::{resolve_grain, GrainMotion, SphereParams};

/// Owned grains (local indices `0..own`) followed by halo grains: copies,
/// read once from the snapshot, solved in place, written out once.
#[derive(Default)]
pub(crate) struct RegionBuffer {
    own: usize,
    pos: Vec<[i32; 3]>,
    vel: Vec<[i16; 3]>,
    jitter: Vec<f32>,
    rows: Vec<u32>,
    window: RegionWindow,
    window_cell: Vec<u64>,
    bins: CellBins,
    nbr_start: Vec<u32>,
    nbrs: Vec<u32>,
}

impl RegionBuffer {
    /// Copy the region's grains and its halo: grains of other blocks within
    /// one cell of the region. Returns the halo size.
    pub fn load(&mut self, partition: &RegionPartition, region: &Region) -> usize {
        self.clear();
        self.window = RegionWindow::around(partition.grid(), region, 1);
        for record in &partition.sorted()[region.start..region.end] {
            self.push_grain(partition, record, true);
        }
        self.own = region.len();
        let window = self.window;
        gather_halo(partition, region, &window, |record| self.push_grain(partition, record, false));
        self.pos.len() - self.own
    }

    /// Build every owned grain's neighbour list (centre distance ≤
    /// `diameter`) from the 27 cells around it. Returns the number of
    /// distinct pairs this region is responsible for counting: owned-owned
    /// pairs once, owned-halo pairs only when the owned grain has the lower
    /// storage row, so the sum over regions counts each pair once.
    pub fn build_contacts(&mut self, diameter: i32) -> u64 {
        self.bins.bin(&self.window_cell, self.window.cell_count());
        let reach_sq = i64::from(diameter) * i64::from(diameter);
        let [wx, _, wz] = self.window.dims;
        let mut pairs = 0u64;
        self.nbr_start.push(0);
        for i in 0..self.own {
            // Owned grains never sit in the halo, so all 27 cells are in the window.
            let cell = self.window_cell[i];
            for dy in [-1i64, 0, 1] {
                for dz in [-1i64, 0, 1] {
                    let centre = (cell as i64 + (dy * wz as i64 + dz) * wx as i64) as u64;
                    for &j in self.bins.cells(centre - 1, centre + 1) {
                        let j_us = j as usize;
                        if j_us == i || !self.within(i, j_us, reach_sq) {
                            continue;
                        }
                        self.nbrs.push(j);
                        let counted_here =
                            if j_us < self.own { j_us > i } else { self.rows[i] < self.rows[j_us] };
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
    /// a fixed spatial order makes every grain drift the same way. Sweeps
    /// therefore alternate direction (symmetric Gauss-Seidel), and neighbour
    /// lists are ordered by a hash of the neighbour's row, not by position.
    pub fn solve(&mut self, params: &SphereParams, iterations: usize) {
        for sweep in 0..iterations {
            let backward = sweep % 2 == 1;
            for k in 0..self.own {
                let i = if backward { self.own - 1 - k } else { k };
                let list = &self.nbrs[self.nbr_start[i] as usize..self.nbr_start[i + 1] as usize];
                let pos = &self.pos;
                let motion = GrainMotion { pos: pos[i], vel: self.vel[i] };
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
            *slot = GrainMotion { pos: self.pos[i], vel: self.vel[i] };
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

    fn push_grain(&mut self, partition: &RegionPartition, record: &GrainRecord, owned: bool) {
        let local = self.window.local(partition.grid().relative(record.cell));
        let local = local.expect("gathered grains lie inside the window");
        self.window_cell.push(self.window.index(local));
        self.pos.push(record.motion.pos);
        self.rows.push(record.row);
        if owned {
            self.vel.push(record.motion.vel);
            self.jitter.push(f32::from(record.jitter_sign));
        }
    }

    #[inline]
    fn within(&self, i: usize, j: usize, reach_sq: i64) -> bool {
        let d = [0, 1, 2].map(|a| i64::from(self.pos[i][a]) - i64::from(self.pos[j][a]));
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= reach_sq
    }
}

/// Fixed pseudo-random key of a storage row (an odd-multiplier hash), so
/// neighbour order carries no direction.
#[inline]
fn scramble(row: u32) -> u32 {
    row.wrapping_mul(0x9E37_79B9).rotate_right(13)
}
