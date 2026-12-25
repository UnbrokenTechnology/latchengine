//! How far grains can move this tick: per-block speed bounds and the list
//! of fast grains.

use super::parts::Parts;
use super::region_partition::RegionPartition;
use rayon::prelude::*;

/// A grain's speed is its largest per-axis displacement over the tick, in
/// units. A grain faster than `fast_speed` is "fast": it is left out of its
/// block's bounds and listed in `fast` (sorted positions, ascending), so one
/// bullet does not make every region's halo deep. Block bounds are kept per
/// axis, so grains falling straight down widen searches only vertically.
#[derive(Default)]
pub(crate) struct MotionBounds {
    fast_speed: u32,
    block_speed: Vec<[u32; 3]>,
    fast: Vec<u32>,
    parts: Parts<u32>,
}

impl MotionBounds {
    pub fn rebuild(&mut self, partition: &RegionPartition, fast_speed: u32) {
        self.fast_speed = fast_speed;
        let sorted = partition.sorted();
        let starts = partition.block_starts();
        self.block_speed.clear();
        self.block_speed.par_extend(starts.par_windows(2).map(|w| {
            let mut bound = [0u32; 3];
            for r in sorted[w[0]..w[1]].iter().filter(|r| r.speed <= fast_speed) {
                for a in 0..3 {
                    bound[a] = bound[a].max(r.disp[a].unsigned_abs());
                }
            }
            bound
        }));
        self.fast.clear();
        let is_fast = |&k: &u32| sorted[k as usize].speed > fast_speed;
        self.parts.gather(sorted.len(), 4_096, true, &mut self.fast, |range, fast| {
            fast.extend((range.start as u32..range.end as u32).filter(is_fast));
        });
    }

    #[inline]
    pub fn fast_speed(&self) -> u32 {
        self.fast_speed
    }

    /// Largest displacement per axis of a slow grain in block `index`.
    #[inline]
    pub fn block_speed(&self, index: usize) -> [u32; 3] {
        self.block_speed[index]
    }

    /// Sorted positions of every fast grain.
    #[inline]
    pub fn fast(&self) -> &[u32] {
        &self.fast
    }

    /// Fast grains among sorted positions `start..end`.
    pub fn fast_in(&self, start: usize, end: usize) -> &[u32] {
        let lo = self.fast.partition_point(|&k| (k as usize) < start);
        let hi = self.fast.partition_point(|&k| (k as usize) < end);
        &self.fast[lo..hi]
    }
}
