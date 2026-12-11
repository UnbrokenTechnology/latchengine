//! How deep a region's halo must be for every possible contact this tick.

use super::motion_bounds::MotionBounds;
use super::region::Region;
use super::region_partition::RegionPartition;

/// Search distances of one region, in units.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RegionReach {
    /// Halo depth in cells, per axis.
    pub halo_cells: [u64; 3],
    /// Bound per axis on the displacement of any slow grain that can reach
    /// an owned grain.
    pub slow_bound: [u32; 3],
}

/// Two grains can touch only if their start points are within `contact +
/// |disp_i| + |disp_j|` per axis (`contact` = diameter + margin). A slow
/// grain within reach of an owned grain lies in the region's blocks or the
/// blocks next to them (fast speed ≤ a block side), so their bound covers
/// it; an owned fast grain may meet any slow grain, bounded by the fast
/// threshold. The halo holds every start point that can be reached, per axis.
pub(crate) fn region_reach(
    partition: &RegionPartition,
    bounds: &MotionBounds,
    region: &Region,
    contact: u32,
    cell_size: u32,
) -> RegionReach {
    let grid = partition.grid();
    let blocks = grid.blocks();
    let lo = |v: i64| v.max(0) as usize;
    let hi = |v: i64, n: usize| (v.min(n as i64 - 1)) as usize;
    let (bx0, bx1) = (i64::from(region.bx0), i64::from(region.bx1));
    let (by, bz) = (i64::from(region.by), i64::from(region.bz));
    let mut slow_bound = [0u32; 3];
    for y in lo(by - 1)..=hi(by + 1, blocks[1]) {
        for z in lo(bz - 1)..=hi(bz + 1, blocks[2]) {
            for x in lo(bx0 - 1)..=hi(bx1, blocks[0]) {
                let block = bounds.block_speed(grid.block_index([x, y, z]));
                for a in 0..3 {
                    slow_bound[a] = slow_bound[a].max(block[a]);
                }
            }
        }
    }
    let sorted = partition.sorted();
    let own_fast = bounds.fast_in(region.start, region.end).iter().map(|&k| sorted[k as usize].speed).max();
    let fast_reach = own_fast.map_or(0, |s| u64::from(s) + u64::from(bounds.fast_speed()));
    let halo_cells = slow_bound.map(|b| {
        let reach = u64::from(contact) + (2 * u64::from(b)).max(fast_reach);
        reach.div_ceil(u64::from(cell_size)).max(1)
    });
    RegionReach { halo_cells, slow_bound }
}
