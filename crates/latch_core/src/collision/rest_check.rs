//! After a region's solve: which grains ended still, and which sleeping
//! grains the awake ones disturbed.

use super::region_buffer::RegionBuffer;
use super::vec3::{add, dot, offset, sub};
use super::wake_marks::WakeMarks;
use super::SphereParams;

impl RegionBuffer {
    /// For every awake owned grain: `still` if it moved at most
    /// `rest_speed` units per axis and ends overlapping no listed grain by
    /// more than `rest_overlap`. An awake grain that moved more than
    /// `wake_speed` per axis marks every sleeping grain on its contact list
    /// (it may have supported it, or hit it) to wake next tick. Grains of a
    /// moving locked cluster are left out: their cluster looks for hits itself.
    pub fn check_rest(&mut self, params: &SphereParams, marks: &WakeMarks) {
        let sleep = params.sleep;
        if sleep.ticks == 0 {
            return;
        }
        let diameter = params.diameter as f32;
        for i in 0..self.own {
            if self.asleep[i] {
                continue;
            }
            let moved = add(self.shift[i], self.off[i]);
            let step = moved.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let mut worst = 0.0f32;
            for n in self.nbr_start[i] as usize..self.nbr_start[i + 1] as usize {
                let j = self.nbrs[n] as usize;
                if step > sleep.wake_speed as f32 && self.asleep[j] && !self.falling[j] {
                    marks.mark(self.rows[j]);
                }
                let gap = add(offset(self.start[i], self.start[j]), sub(moved, add(self.shift[j], self.off[j])));
                worst = worst.max(diameter - dot(gap, gap).sqrt());
            }
            self.still[i] = step <= sleep.rest_speed as f32 && worst <= sleep.rest_overlap as f32;
        }
    }
}
