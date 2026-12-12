//! Groups of grains joined pair by pair from any number of threads.

use rayon::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Union-find in which the root of a group is always its smallest index, so
/// the groups and their roots do not depend on the order (or the threads)
/// the pairs were joined in.
#[derive(Default)]
pub(crate) struct JoinSets {
    parent: Vec<AtomicU32>,
}

impl JoinSets {
    /// `len` groups of one.
    pub fn reset(&mut self, len: usize) {
        self.parent.resize_with(len, AtomicU32::default);
        self.parent
            .par_iter_mut()
            .enumerate()
            .for_each(|(i, p)| *p.get_mut() = i as u32);
    }

    /// The smallest index in `i`'s group (once all joins are done).
    #[inline]
    pub fn root(&self, mut i: u32) -> u32 {
        loop {
            let p = self.parent[i as usize].load(Relaxed);
            if p == i {
                return i;
            }
            let above = self.parent[p as usize].load(Relaxed);
            // Shorten the path; parents only ever get smaller.
            self.parent[i as usize].fetch_min(above, Relaxed);
            i = above;
        }
    }

    pub fn join(&self, a: u32, b: u32) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        while a != b {
            let (lo, hi) = (a.min(b), a.max(b));
            let hooked = self.parent[hi as usize].compare_exchange(hi, lo, Relaxed, Relaxed);
            if hooked.is_ok() {
                return;
            }
            (a, b) = (self.root(lo), self.root(hi));
        }
    }
}
