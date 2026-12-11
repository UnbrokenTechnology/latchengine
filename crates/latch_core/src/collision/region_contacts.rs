//! Swept broadphase of one region: which pairs' paths come close this tick.

use super::capsule_distance::segment_distance_sq;
use super::region_buffer::RegionBuffer;
use super::vec3::offset;

impl RegionBuffer {
    /// List, for every owned grain, the grains whose path comes within
    /// `contact` (diameter + margin) of its own path at some point of the
    /// tick (closest distance between the capsule axes). Slow candidates come
    /// from the window cells around the grain's path; fast grains are tested
    /// one by one. Sleeping owned grains get no list. Returns the number of
    /// distinct pairs this region counts: owned-owned pairs once, owned-halo
    /// pairs only when the owned grain has the lower storage row, pairs with
    /// a sleeping grain from the awake side, so the sum over regions counts
    /// each pair once.
    pub fn build_contacts(&mut self, contact: u32, cell_size: i32, fast_speed: u32) -> u64 {
        self.bins.bin(&self.window_cell[..self.binned], self.window.cell_count());
        let reach = self.reach.expect("load runs first");
        let contact_sq = (contact as f32) * (contact as f32);
        let mut pairs = 0u64;
        self.nbr_start.push(0);
        for i in 0..self.own {
            if self.asleep[i] {
                // Asleep: not solved; awake grains list it as a fixed obstacle.
                self.nbr_start.push(self.nbrs.len() as u32);
                continue;
            }
            let bound = if self.speed[i] > fast_speed { [fast_speed; 3] } else { reach.slow_bound };
            let grow = bound.map(|b| i64::from(contact) + i64::from(b));
            let (lo, hi) = self.cell_box(i, grow, cell_size);
            for wy in lo[1]..=hi[1] {
                for wz in lo[2]..=hi[2] {
                    let first = self.window.index([lo[0], wy, wz]);
                    let last = first + (hi[0] - lo[0]);
                    for k in 0..self.bins.cells(first, last).len() {
                        let j = self.bins.cells(first, last)[k] as usize;
                        if j != i && self.speed[j] <= fast_speed {
                            pairs += self.consider(i, j, contact_sq);
                        }
                    }
                }
            }
            for k in 0..self.fast_items.len() {
                let j = self.fast_items[k] as usize;
                if j != i {
                    pairs += self.consider(i, j, contact_sq);
                }
            }
            let list_start = *self.nbr_start.last().unwrap() as usize;
            let rows = &self.rows;
            self.nbrs[list_start..].sort_unstable_by_key(|&j| (scramble(rows[j as usize]), j));
            self.nbr_start.push(self.nbrs.len() as u32);
        }
        pairs
    }

    /// Add `j` to `i`'s list if their paths come within reach; returns 1 if
    /// this region counts the pair.
    #[inline]
    fn consider(&mut self, i: usize, j: usize, contact_sq: f32) -> u64 {
        // Cheap reject: the two path boxes, grown by the contact distance, miss.
        let contact = contact_sq.sqrt();
        let apart = (0..3).any(|a| {
            let gap = (self.start[i][a] as f32 - self.start[j][a] as f32).abs();
            gap - self.disp[i][a].abs() - self.disp[j][a].abs() > contact
        });
        if apart {
            return 0;
        }
        let r = offset(self.start[i], self.start[j]);
        if segment_distance_sq(r, self.disp[i], self.disp[j]) > contact_sq {
            return 0;
        }
        self.nbrs.push(j as u32);
        // A pair with a sleeping grain is counted from its awake side.
        let counted_here = if self.asleep[j] {
            true
        } else if j < self.own {
            j > i
        } else {
            self.rows[i] < self.rows[j]
        };
        u64::from(counted_here)
    }

    /// Window cells (inclusive, per axis) holding every start point within
    /// `grow[axis]` of grain `i`'s path box.
    fn cell_box(&self, i: usize, grow: [i64; 3], cell_size: i32) -> ([u64; 3], [u64; 3]) {
        let (mut lo, mut hi) = ([0u64; 3], [0u64; 3]);
        for a in 0..3 {
            let (p, d) = (i64::from(self.start[i][a]), self.disp[i][a] as i64);
            let first = self.grid.relative_axis((p.min(p + d) - grow[a]).div_euclid(i64::from(cell_size)), a);
            let last = self.grid.relative_axis((p.max(p + d) + grow[a]).div_euclid(i64::from(cell_size)), a);
            let top = self.window.dims[a] as i64 - 1;
            debug_assert!(first >= self.window.origin[a] && last - self.window.origin[a] <= top);
            lo[a] = (first - self.window.origin[a]).clamp(0, top) as u64;
            hi[a] = (last - self.window.origin[a]).clamp(0, top) as u64;
        }
        (lo, hi)
    }
}

/// Fixed pseudo-random key of a storage row (an odd-multiplier hash), so
/// neighbour order carries no direction.
#[inline]
fn scramble(row: u32) -> u32 {
    row.wrapping_mul(0x9E37_79B9).rotate_right(13)
}
