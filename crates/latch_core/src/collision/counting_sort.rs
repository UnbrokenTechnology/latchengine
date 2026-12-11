//! Stable counting sort used by the partition, parallel over chunks.

use super::disjoint_writer::DisjointWriter;
use rayon::prelude::*;

/// Input chunk length; fixed, so the work split never depends on the
/// thread count (the result would not either: the sort is stable).
const CHUNK: usize = 16_384;

/// Sort `src` into `dst` by `key` (each `< buckets`), keeping the input
/// order of equal keys. Returns the start of every bucket in `dst`, plus
/// `dst.len()` at the end.
///
/// Each chunk counts its keys, a prefix sum gives every (bucket, chunk)
/// pair its own output range, and chunks scatter into their ranges in
/// parallel.
pub(crate) fn counting_sort<T: Copy + Default + Send + Sync>(
    src: &[T],
    dst: &mut Vec<T>,
    buckets: usize,
    key: impl Fn(&T) -> usize + Sync,
) -> Vec<usize> {
    let mut cursors: Vec<Vec<usize>> = src
        .par_chunks(CHUNK)
        .map(|chunk| {
            let mut counts = vec![0usize; buckets];
            for item in chunk {
                counts[key(item)] += 1;
            }
            counts
        })
        .collect();

    let mut starts = vec![0usize; buckets + 1];
    let mut running = 0usize;
    for b in 0..buckets {
        starts[b] = running;
        for counts in cursors.iter_mut() {
            let count = counts[b];
            counts[b] = running;
            running += count;
        }
    }
    starts[buckets] = running;
    assert_eq!(running, src.len(), "bucket counts must cover the input");

    // Every slot is written below, so only a length change needs filling.
    dst.resize(src.len(), T::default());
    let out = DisjointWriter::new(dst.as_mut_slice());
    src.par_chunks(CHUNK)
        .zip(cursors.par_iter_mut())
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
