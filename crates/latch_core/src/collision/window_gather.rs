//! Visit the halo grains of a region: every grain in its window but
//! outside its own blocks, in a fixed order.

use super::grain_record::GrainRecord;
use super::region::Region;
use super::region_partition::RegionPartition;
use super::region_window::RegionWindow;

/// Calls `visit` for every grain of the window outside the region's blocks,
/// block by block (y, z, x order), inside a block in rank order. Runs are
/// merged where the window covers whole rows or layers of a block, so a
/// thick halo costs few lookups; a block holding fewer grains than the
/// lookups it would need is scanned and filtered instead.
pub(crate) fn gather_halo(
    partition: &RegionPartition,
    region: &Region,
    window: &RegionWindow,
    mut visit: impl FnMut(&GrainRecord),
) {
    let side = partition.grid().side() as i64;
    let lo = window.origin;
    let hi = [0, 1, 2].map(|a| lo[a] + window.dims[a] as i64); // exclusive
    let block_lo = lo.map(|v| v.div_euclid(side));
    let block_hi = hi.map(|v| (v - 1).div_euclid(side));
    let sorted = partition.sorted();
    let owned = |b: [i64; 3]| {
        b[1] == i64::from(region.by)
            && b[2] == i64::from(region.bz)
            && b[0] >= i64::from(region.bx0)
            && b[0] < i64::from(region.bx1)
    };
    for by in block_lo[1]..=block_hi[1] {
        for bz in block_lo[2]..=block_hi[2] {
            for bx in block_lo[0]..=block_hi[0] {
                let b = [bx, by, bz];
                if owned(b) {
                    continue;
                }
                // In-block cell range covered by the window, per axis.
                let span = |a: usize| {
                    let first = (lo[a] - b[a] * side).max(0) as usize;
                    let last = ((hi[a] - b[a] * side).min(side)) as usize; // exclusive
                    (first, last)
                };
                let ((x0, x1), (y0, y1), (z0, z1)) = (span(0), span(1), span(2));
                let s = side as usize;
                let full_x = x0 == 0 && x1 == s;
                let full_xz = full_x && z0 == 0 && z1 == s;
                let rank = |x: usize, y: usize, z: usize| (y * s + z) * s + x;
                let whole_block = partition.cell_run(b, 0, s * s * s);
                let lookups = if full_xz { 1 } else if full_x { y1 - y0 } else { (y1 - y0) * (z1 - z0) };
                if lookups >= whole_block.len() {
                    // Few grains in a big block (sparse worlds): scan and filter.
                    let grid = partition.grid();
                    for record in &sorted[whole_block] {
                        if window.local(grid.relative(record.cell)).is_some() {
                            visit(record);
                        }
                    }
                    continue;
                }
                let mut push = |r0: usize, r1: usize| {
                    for record in &sorted[partition.cell_run(b, r0, r1)] {
                        visit(record);
                    }
                };
                if full_xz {
                    push(rank(0, y0, 0), rank(0, y1, 0));
                    continue;
                }
                for y in y0..y1 {
                    if full_x {
                        push(rank(0, y, z0), rank(0, y, z1));
                        continue;
                    }
                    for z in z0..z1 {
                        push(rank(x0, y, z), rank(x1, y, z));
                    }
                }
            }
        }
    }
}
