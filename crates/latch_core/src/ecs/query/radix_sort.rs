//! Stable parallel radix sort that keeps its memory between calls.

use crate::collision::DisjointWriter;
use rayon::prelude::*;

/// Input chunk length. Fixed, so that the split never depends on the thread
/// count (the result would not either: the sort is stable).
const CHUNK: usize = 16_384;

/// Memory a sort needs, kept from tick to tick.
pub(super) struct SortScratch<T> {
    spare: Vec<T>,
    counts: Vec<[u32; 256]>,
}

impl<T> Default for SortScratch<T> {
    fn default() -> Self {
        Self {
            spare: Vec::new(),
            counts: Vec::new(),
        }
    }
}

impl<T: Copy + Default + Send + Sync> SortScratch<T> {
    /// Sort by `key`; equal keys keep their order. Bytes of the key in which
    /// all items agree cost nothing.
    pub fn sort(&mut self, items: &mut Vec<T>, key: impl Fn(&T) -> u64 + Sync) {
        let n = items.len();
        assert!(u32::try_from(n).is_ok(), "more than 2^32 items");
        let (ones, all) = items
            .par_chunks(CHUNK)
            .map(|chunk| {
                chunk.iter().fold((0, u64::MAX), |(or, and), item| {
                    (or | key(item), and & key(item))
                })
            })
            .reduce(|| (0, u64::MAX), |a, b| (a.0 | b.0, a.1 & b.1));
        let varying = ones & !all;
        self.spare.resize(n, T::default());
        self.counts.resize(n.div_ceil(CHUNK), [0; 256]);
        let mut shift = 0;
        while shift < 64 && varying >> shift != 0 {
            // Start each byte at a bit that differs.
            shift += (varying >> shift).trailing_zeros();
            self.pass(items, |item| (key(item) >> shift) as u8);
            shift += 8;
        }
    }

    fn pass(&mut self, items: &mut Vec<T>, digit: impl Fn(&T) -> u8 + Sync) {
        items
            .par_chunks(CHUNK)
            .zip(self.counts.par_iter_mut())
            .for_each(|(chunk, counts)| {
                *counts = [0; 256];
                for item in chunk {
                    counts[usize::from(digit(item))] += 1;
                }
            });
        // Each (digit, chunk) pair gets its own range of the output.
        let mut start = 0u32;
        for value in 0..256 {
            for counts in &mut self.counts {
                start += std::mem::replace(&mut counts[value], start);
            }
        }
        let out = DisjointWriter::new(&mut self.spare);
        items
            .par_chunks(CHUNK)
            .zip(self.counts.par_iter_mut())
            .for_each(|(chunk, next)| {
                for item in chunk {
                    let slot = &mut next[usize::from(digit(item))];
                    // SAFETY: this chunk writes as many items of the digit as
                    // it counted, into the range the sum above gave to this
                    // (digit, chunk) pair alone.
                    unsafe { out.write(*slot as usize, *item) };
                    *slot += 1;
                }
            });
        std::mem::swap(items, &mut self.spare);
    }
}

/// Sort every run of neighbours with the same `run` value by `key`, which
/// must differ within a run.
pub(super) fn sort_runs<T: Send>(
    items: &mut [T],
    run: impl Fn(&T) -> u64 + Sync + Copy,
    key: impl Fn(&T) -> u64 + Sync + Copy,
) {
    if items.len() > CHUNK {
        // Cut where a run ends, at or after the middle.
        let middle = items.len() / 2;
        let value = run(&items[middle]);
        let cut = middle + items[middle..].partition_point(|item| run(item) == value);
        if cut < items.len() {
            let (left, right) = items.split_at_mut(cut);
            rayon::join(|| sort_runs(left, run, key), || sort_runs(right, run, key));
            return;
        }
    }
    for same in items.chunk_by_mut(|a, b| run(a) == run(b)) {
        if same.len() > 1 {
            same.sort_unstable_by_key(key);
        }
    }
}
