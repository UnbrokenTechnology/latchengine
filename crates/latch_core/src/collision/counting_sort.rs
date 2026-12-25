//! Stable counting sort used by the partition, parallel over chunks.

use super::disjoint_writer::DisjointWriter;
use rayon::prelude::*;

/// Input chunk length; fixed, so the work split never depends on the
/// thread count (the result would not either: the sort is stable).
const CHUNK: usize = 16_384;

/// What a sort counts in, kept for the next one.
#[derive(Default)]
pub(crate) struct CountingMemory {
    /// Per chunk, where its next item of each bucket goes.
    cursors: Vec<usize>,
    starts: Vec<usize>,
}

#[cfg(test)]
impl CountingMemory {
    pub fn scribble(&mut self) {
        (self.cursors, self.starts) = (vec![9; 99], vec![8; 77]);
    }
}

/// Sort `src` into `dst` by `key` (each `< buckets`), keeping the input
/// order of equal keys. Returns the start of every bucket in `dst`, plus
/// `dst.len()` at the end.
///
/// Each chunk counts its keys, a prefix sum gives every (bucket, chunk)
/// pair its own output range, and chunks scatter into their ranges in
/// parallel.
pub(crate) fn counting_sort<'m, T: Copy + Default + Send + Sync>(
    src: &[T],
    dst: &mut Vec<T>,
    buckets: usize,
    key: impl Fn(&T) -> usize + Sync,
    memory: &'m mut CountingMemory,
) -> &'m [usize] {
    let CountingMemory { cursors, starts } = memory;
    cursors.clear();
    cursors.resize(src.len().div_ceil(CHUNK) * buckets, 0);
    src.par_chunks(CHUNK)
        .zip(cursors.par_chunks_mut(buckets))
        .for_each(|(chunk, counts)| {
            for item in chunk {
                counts[key(item)] += 1;
            }
        });

    starts.clear();
    let mut running = 0usize;
    for b in 0..buckets {
        starts.push(running);
        for counts in cursors.chunks_mut(buckets) {
            let count = counts[b];
            counts[b] = running;
            running += count;
        }
    }
    starts.push(running);
    assert_eq!(running, src.len(), "bucket counts must cover the input");

    // Every slot is written below, so only a length change needs filling.
    dst.resize(src.len(), T::default());
    let out = DisjointWriter::new(dst.as_mut_slice());
    src.par_chunks(CHUNK)
        .zip(cursors.par_chunks_mut(buckets))
        .for_each(|(chunk, cursor)| {
            for item in chunk {
                let slot = &mut cursor[key(item)];
                // SAFETY: the prefix sum gave this (bucket, chunk) pair the
                // range `slot..slot + count`, disjoint from every other pair's,
                // and the chunk writes exactly `count` items of that bucket.
                unsafe { out.write(*slot, *item) };
                *slot += 1;
            }
        });
    starts
}
