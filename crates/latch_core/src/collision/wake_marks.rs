//! Sleeping grains to wake next tick, marked by any region.

use std::sync::atomic::{AtomicBool, Ordering};

/// One flag per storage row. Regions mark sleeping grains (their own or
/// halo copies) that an awake grain disturbed; a mark is a set, so the
/// result does not depend on which region marks first.
#[derive(Default)]
pub(crate) struct WakeMarks {
    flags: Vec<AtomicBool>,
}

impl WakeMarks {
    pub fn reset(&mut self, grains: usize) {
        self.flags.clear();
        self.flags.resize_with(grains, AtomicBool::default);
    }

    #[inline]
    pub fn mark(&self, row: u32) {
        self.flags[row as usize].store(true, Ordering::Relaxed);
    }

    #[inline]
    pub fn is_marked(&self, row: u32) -> bool {
        self.flags[row as usize].load(Ordering::Relaxed)
    }
}
