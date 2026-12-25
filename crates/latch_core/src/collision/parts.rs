//! What several threads work in at once, kept from tick to tick.
//!
//! What one thread or task once had room for, all others have too: a tick
//! asks for memory only if something is bigger than anything before it, not
//! because the same work landed somewhere else.

use rayon::prelude::*;
use std::ops::Range;
use std::sync::Mutex;

/// One list per task.
pub(crate) struct Parts<T> {
    lists: Vec<Vec<T>>,
    /// The longest list so far.
    longest: usize,
}

impl<T> Default for Parts<T> {
    fn default() -> Self {
        Self { lists: Vec::new(), longest: 0 }
    }
}

/// The most entries per number that every list gets room for. One huge body
/// may leave a very long list; not all of them have to be that long.
const ROOM: usize = 16;

impl<T: Copy + Send + Sync> Parts<T> {
    /// Let `fill` add what it finds for each `size` numbers of `0..count` to
    /// a list, on all `threads` or on this one. All of it is appended to
    /// `out` in the order of the numbers.
    pub fn gather(&mut self, count: usize, size: usize, threads: bool, out: &mut Vec<T>, fill: impl Fn(Range<usize>, &mut Vec<T>) + Sync) {
        let tasks = count.div_ceil(size);
        if !threads || tasks <= 1 {
            fill(0..count, out);
            return;
        }
        if self.lists.len() < tasks {
            self.lists.resize_with(tasks, Vec::new);
        }
        // In powers of two, so that they do not all grow a little again and
        // again.
        let room = self.longest.clamp(size, ROOM * size).next_power_of_two();
        let parts = &mut self.lists[..tasks];
        parts.par_iter_mut().enumerate().for_each(|(task, part)| {
            // Not filled in place: the lengths of the lists lie side by
            // side, and threads that write them would wait for each other.
            let mut list = std::mem::take(part);
            list.clear();
            list.reserve(room);
            fill(task * size..count.min((task + 1) * size), &mut list);
            *part = list;
        });
        self.longest = parts.iter().map(Vec::len).fold(self.longest, usize::max);
        out.reserve(parts.iter().map(Vec::len).sum());
        parts.iter().for_each(|part| out.extend_from_slice(part));
    }
}

/// Call `task` for every run of `items`, run `r` being the items from
/// `start(r)` to `start(r + 1)`, on all threads, and `merge` what it returns.
/// Runs with no more than `few` items together stay on one thread. There
/// has to be a run.
pub(crate) fn each_run<T: Send, R: Send>(
    runs: Range<usize>,
    items: &mut [T],
    few: usize,
    start: &(impl Fn(usize) -> usize + Sync),
    task: &(impl Fn(usize, &mut [T]) -> R + Sync),
    merge: &(impl Fn(R, R) -> R + Sync),
) -> R {
    debug_assert_eq!(items.len(), start(runs.end) - start(runs.start));
    if runs.len() == 1 {
        return task(runs.start, items);
    }
    let middle = runs.start + runs.len() / 2;
    let one_thread = items.len() <= few;
    let (items, later) = items.split_at_mut(start(middle) - start(runs.start));
    let mut first = || each_run(runs.start..middle, items, few, start, task, merge);
    let mut second = || each_run(middle..runs.end, later, few, start, task, merge);
    let (a, b) = if one_thread { (first(), second()) } else { rayon::join(first, second) };
    merge(a, b)
}

/// Something a thread works in.
pub(crate) trait Scratch: Default + Send {
    /// Have room for at least as much as `other` has.
    fn match_room(&mut self, other: &Self);
}

/// Every list has room for this many from the start, so that the first big
/// thing a scene meets rarely needs more.
const AT_LEAST: usize = 64;

/// Room in `list` for as much as fits in `other`.
pub(crate) fn match_room<T>(list: &mut Vec<T>, other: &Vec<T>) {
    list.clear();
    list.reserve_exact(other.capacity().max(AT_LEAST));
}

/// One `T` per thread. (Far enough apart that threads do not wait for each
/// other's cache lines.)
#[derive(Default)]
pub(crate) struct PerThread<T>(Vec<Apart<T>>);

#[derive(Default)]
#[repr(align(128))]
struct Apart<T>(Mutex<T>);

impl<T: Scratch> PerThread<T> {
    /// One for each thread there is now, all with room for the same.
    pub fn ready(&mut self) -> &Self {
        let threads = rayon::current_num_threads();
        if self.0.len() < threads {
            self.0.resize_with(threads, Apart::default);
        }
        let (first, others) = self.0.split_first_mut().expect("there is at least one thread");
        let first = first.0.get_mut().unwrap_or_else(|e| e.into_inner());
        for other in &mut *others {
            first.match_room(other.0.get_mut().unwrap_or_else(|e| e.into_inner()));
        }
        for other in others {
            other.0.get_mut().unwrap_or_else(|e| e.into_inner()).match_room(first);
        }
        self
    }

    /// Work in this thread's. It holds what some earlier work left there.
    pub fn with<R>(&self, work: impl FnOnce(&mut T) -> R) -> R {
        let thread = rayon::current_thread_index().unwrap_or(0) % self.0.len();
        work(&mut self.0[thread].0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_run_gets_its_items() {
        let starts = [0, 0, 5, 6, 6, 40, 41, 100];
        for few in [0, 10, 1_000] {
            let mut items = vec![9; 100];
            let task = |run: usize, items: &mut [usize]| {
                items.fill(run);
                (vec![run], items.len())
            };
            let merge = |(mut runs, a): (Vec<usize>, usize), (more, b): (Vec<usize>, usize)| {
                runs.extend(more);
                (runs, a + b)
            };
            assert_eq!(each_run(0..7, &mut items, few, &|r| starts[r], &task, &merge), ((0..7).collect(), 100));
            assert!((0..7).all(|r| items[starts[r]..starts[r + 1]].iter().all(|&i| i == r)));
        }
    }

    /// What the longest work of one thread needed, every thread has.
    #[test]
    fn every_thread_has_room_for_what_one_of_them_needed() {
        #[derive(Default)]
        struct List(Vec<u8>);
        impl Scratch for List {
            fn match_room(&mut self, other: &Self) {
                match_room(&mut self.0, &other.0);
            }
        }
        let pool = rayon::ThreadPoolBuilder::new().num_threads(3).build().unwrap();
        let mut scratch = PerThread::<List>::default();
        for (thread, length) in [(1, 1_000), (2, 5_000), (0, 9_000)] {
            pool.install(|| scratch.ready());
            assert_eq!(scratch.0.len(), 3);
            scratch.0[thread].0.get_mut().unwrap().0.resize(length, 1);
            pool.install(|| scratch.ready());
            assert!(scratch.0.iter_mut().all(|s| s.0.get_mut().unwrap().0.capacity() >= length));
        }
    }

    #[test]
    fn everything_comes_out_in_order_whatever_was_there_before() {
        let mut parts = Parts::default();
        for (count, threads) in [(1_000, true), (70, true), (0, true), (9, true), (700, false), (1_001, true)] {
            let mut out = vec![7];
            parts.gather(count, 10, threads, &mut out, |range, list| list.extend(range.filter(|n| n % 3 != 1)));
            assert!(out.into_iter().eq(std::iter::once(7).chain((0..count).filter(|n| n % 3 != 1))));
        }
    }
}
