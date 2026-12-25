//! Finds the pairs of boxes that overlap.
//!
//! Every box is in one cell of one grid. There is a grid per size: the first
//! has cells as big as the usual box, each further one cells twice as big,
//! and a box is in the first grid whose cells are no smaller than it. So the
//! boxes of a grid that overlap a box no bigger than their cells have their
//! centers in the few cells around it, whatever the mix of sizes, and a big
//! or fast body costs the others one more look into a nearly empty grid.
//! Grids that would hold no box are left out.
//!
//! The boxes are rounded outward: what is found is a little more than what
//! overlaps, never less. The caller tests the pairs.

use super::memory::filled;
use crate::collision::counting_sort::{counting_sort, CountingMemory};
use crate::collision::parts::Parts;
use rayon::prelude::*;

/// Boxes are kept in steps of 8 units (`1 << STEP`), so that any box around
/// the path of a body fits in `i32`.
const STEP: u32 = 3;

/// Bodies per parallel task (only scheduling, never the result). Small, so
/// that a few hundred bodies already keep the other threads busy: once they
/// fall asleep, the solver's first pass has to wait for them.
const TASK: usize = 128;

/// From this many boxes on, a grid is filled on all threads, in this many
/// ranges of slots.
const MANY: usize = 4_096;
const RANGES: usize = 64;

/// Odd multipliers that spread the rows of a grid too big for a plain table.
const SPREAD: [u64; 2] = [0x9e37_79b1, 0x85eb_ca77];

/// A box, rounded outward to whole steps.
#[derive(Clone, Copy, Default)]
pub(crate) struct CoarseBox {
    lo: [i32; 3],
    hi: [i32; 3],
}

impl CoarseBox {
    pub fn around(lo: [i64; 3], hi: [i64; 3]) -> Self {
        Self { lo: lo.map(|v| (v >> STEP) as i32), hi: hi.map(|v| ((v + (1 << STEP) - 1) >> STEP) as i32) }
    }

    fn center(&self) -> [i64; 3] {
        [0, 1, 2].map(|a| (i64::from(self.lo[a]) + i64::from(self.hi[a])) >> 1)
    }

    fn longest_side(&self) -> i64 {
        (0..3).map(|a| i64::from(self.hi[a]) - i64::from(self.lo[a])).max().unwrap_or(0)
    }

    #[inline]
    fn overlaps(&self, other: &Self) -> bool {
        // Without `&&`: which side misses is not predictable.
        (0..3).fold(true, |all, a| all & (self.lo[a] <= other.hi[a]) & (other.lo[a] <= self.hi[a]))
    }
}

/// A box in a grid, with its cell and its index among all boxes.
#[derive(Clone, Copy, Default)]
struct Item {
    bounds: CoarseBox,
    cell: [u32; 3],
    index: u32,
}

#[derive(Default)]
struct Grid {
    /// The indices of its boxes, ascending. Without any, the rest is of an
    /// earlier tick.
    members: Vec<u32>,
    /// No box in the grid has a longer side.
    cell_size: i64,
    /// Low corner of cell `[0, 0, 0]`, and the number of cells per axis.
    origin: [i64; 3],
    cells: [i64; 3],
    /// A cell's slot is `x + y * row[0] + z * row[1]`, cut by `mask`. Cells
    /// share a slot only if there are far more cells than boxes.
    row: [u64; 2],
    mask: u64,
    /// The items of slot `s` are `items[starts[s]..starts[s + 1]]`.
    starts: Vec<u32>,
    items: Vec<Item>,
}

impl Grid {
    /// Become the grid of the boxes `members`.
    fn fill(&mut self, boxes: &[CoarseBox], cell_size: i64, work: &mut Filling) {
        let centers = self.members.iter().map(|&i| boxes[i as usize].center());
        let (lo, hi) = centers.fold(([i64::MAX; 3], [i64::MIN; 3]), |(lo, hi), c| {
            ([0, 1, 2].map(|a| lo[a].min(c[a])), [0, 1, 2].map(|a| hi[a].max(c[a])))
        });
        let cells = [0, 1, 2].map(|a| (hi[a] - lo[a]) / cell_size + 1);
        let table = (2 * self.members.len()).next_power_of_two().max(64);
        let all = cells.iter().fold(1i64, |n, &c| n.saturating_mul(c));
        let (row, mask, slots) = if all <= 2 * table as i64 {
            ([cells[0] as u64, (cells[0] * cells[1]) as u64], u64::MAX, all as usize)
        } else {
            (SPREAD, table as u64 - 1, table)
        };
        (self.cell_size, self.origin, self.cells, self.row, self.mask) = (cell_size, lo, cells, row, mask);
        let grid = &*self;
        let cell = |index: u32| grid.cell_of(boxes[index as usize].center()).map(|c| c as u32);
        grid.members.par_iter().with_min_len(2_048).map(|&i| (grid.slot(cell(i)) as u32, i)).collect_into_vec(&mut work.entries);
        let (mut starts, mut items) = (std::mem::take(&mut self.starts), std::mem::take(&mut self.items));
        work.sort_by_slot(&mut starts, slots);
        let grid = &*self;
        let cell = |index: u32| grid.cell_of(boxes[index as usize].center()).map(|c| c as u32);
        let item = |&(_, i): &(u32, u32)| Item { bounds: boxes[i as usize], cell: cell(i), index: i };
        work.sorted.par_iter().with_min_len(2_048).map(item).collect_into_vec(&mut items);
        (self.starts, self.items) = (starts, items);
    }

    fn cell_of(&self, point: [i64; 3]) -> [i64; 3] {
        [0, 1, 2].map(|a| (point[a] - self.origin[a]).div_euclid(self.cell_size))
    }

    #[inline]
    fn slot(&self, [x, y, z]: [u32; 3]) -> usize {
        let at = u64::from(x).wrapping_add(u64::from(y).wrapping_mul(self.row[0])).wrapping_add(u64::from(z).wrapping_mul(self.row[1]));
        (at & self.mask) as usize
    }

    /// Call `found` for every box of the grid that overlaps `bounds`, which
    /// is no bigger than the grid's cells. With `after`, a cell, only for
    /// boxes in that cell or a later one.
    #[inline]
    fn overlapping(&self, bounds: &CoarseBox, after: Option<[u32; 3]>, mut found: impl FnMut(&Item)) {
        // A center is at most half a cell (rounded up) from its box's sides.
        let half = (self.cell_size + 1) / 2;
        let lo = self.cell_of(bounds.lo.map(|v| i64::from(v) - half));
        let hi = self.cell_of(bounds.hi.map(|v| i64::from(v) + half));
        if (0..3).any(|a| hi[a] < 0 || lo[a] >= self.cells[a]) {
            return;
        }
        let lo = lo.map(|c| c.max(0) as u32);
        let hi = [0, 1, 2].map(|a| hi[a].min(self.cells[a] - 1) as u32);
        let from = after.unwrap_or(lo);
        for z in from[2]..=hi[2] {
            let same_z = after.is_some() && z == from[2];
            for y in (if same_z { from[1] } else { lo[1] })..=hi[1] {
                for x in (if same_z && y == from[1] { from[0] } else { lo[0] })..=hi[0] {
                    let slot = self.slot([x, y, z]);
                    for item in &self.items[self.starts[slot] as usize..self.starts[slot + 1] as usize] {
                        // Another cell's box in this slot is found there.
                        if item.bounds.overlaps(bounds) && item.cell == [x, y, z] {
                            found(item);
                        }
                    }
                }
            }
        }
    }
}

/// What a grid is filled in: (slot, box) entries.
#[derive(Default)]
struct Filling {
    entries: Vec<(u32, u32)>,
    split: Vec<(u32, u32)>,
    sorted: Vec<(u32, u32)>,
    counting: CountingMemory,
}

impl Filling {
    /// Sort `entries` by slot into `sorted`, equal ones in the order they
    /// came. Leaves in `starts` where each slot starts, and the number of
    /// entries at the end.
    ///
    /// Many entries are first split into ranges of slots, which are then
    /// counted and filled on all threads.
    fn sort_by_slot(&mut self, starts: &mut Vec<u32>, slots: usize) {
        let Self { entries, split, sorted, counting } = self;
        let ranges = if entries.len() < MANY { 1 } else { RANGES };
        let width = slots.div_ceil(ranges);
        let all = [0, entries.len()];
        let (from, bounds) = if ranges > 1 {
            let bounds = counting_sort(entries, split, ranges, |&(slot, _)| slot as usize / width, counting);
            (&split[..], bounds)
        } else {
            (&entries[..], &all[..])
        };
        let starts = filled(starts, slots + 1, 0);
        starts[slots] = from.len() as u32;
        // Every entry is written below.
        sorted.resize(from.len(), (0, 0));
        Ranges { from, bounds, width }.fill(0, &mut starts[..slots], sorted);
    }
}

/// Entries that are split into ranges of `width` slots: those of range `r`
/// are `from[bounds[r]..bounds[r + 1]]`.
#[derive(Clone, Copy)]
struct Ranges<'a> {
    from: &'a [(u32, u32)],
    bounds: &'a [usize],
    width: usize,
}

impl Ranges<'_> {
    /// Sort the ranges from `first` on that `starts`, all zero, has slots
    /// for: half of them on another thread, if there is one free.
    fn fill(self, first: usize, starts: &mut [u32], out: &mut [(u32, u32)]) {
        let Self { from, bounds, width } = self;
        let ranges = starts.len().div_ceil(width);
        if ranges > 1 {
            let middle = first + ranges / 2;
            let (starts, later_starts) = starts.split_at_mut(ranges / 2 * width);
            let (out, later_out) = out.split_at_mut(bounds[middle] - bounds[first]);
            rayon::join(|| self.fill(first, starts, out), || self.fill(middle, later_starts, later_out));
            return;
        }
        let (base, first_slot) = (bounds[first], first * width);
        let own = &from[base..bounds[first + 1]];
        for &(slot, _) in own {
            starts[slot as usize - first_slot] += 1;
        }
        let mut end = 0;
        for count in starts.iter_mut() {
            end += *count;
            *count = end;
        }
        // From the back, so that each slot's end walks down to its start.
        for &entry in own.iter().rev() {
            let next = &mut starts[entry.0 as usize - first_slot];
            *next -= 1;
            out[*next as usize] = entry;
        }
        starts.iter_mut().for_each(|start| *start += base as u32);
    }
}

/// What the search works in, kept from tick to tick.
#[derive(Default)]
pub(crate) struct PairMemory {
    /// By size. Those without members are not used.
    grids: Vec<Grid>,
    filling: Filling,
    parts: Parts<(u32, u32)>,
}

#[cfg(test)]
impl PairMemory {
    pub fn scribble(&mut self) {
        let Self { grids, filling: Filling { entries, split, sorted, counting }, parts: _ } = self;
        grids.resize_with(4, Grid::default);
        for grid in grids {
            let (members, starts, items) = (vec![1; 9], vec![7; 9], vec![Item::default(); 9]);
            *grid = Grid { members, starts, items, cell_size: 3, origin: [5; 3], cells: [9; 3], row: [1; 2], mask: 1 };
        }
        [entries, split, sorted].into_iter().for_each(|list| *list = vec![(3, 3); 9]);
        counting.scribble();
    }
}

/// Leave in `pairs` every pair of overlapping boxes for which `wanted`
/// holds, each once, in an order that depends on the boxes only.
pub(crate) fn overlapping_pairs(boxes: &[CoarseBox], wanted: impl Fn(u32, u32) -> bool + Sync, memory: &mut PairMemory, pairs: &mut Vec<(u32, u32)>) {
    let PairMemory { grids, filling, parts } = memory;
    pairs.clear();
    let sides: i64 = boxes.iter().map(CoarseBox::longest_side).sum();
    // An eighth more than the average, or half the boxes of a pile of equal
    // bodies would be in the second grid. Cells of half the size cost more
    // looks than they spare tests.
    let usual = (sides / boxes.len().max(1) as i64 * 9 / 8).max(1);
    grids.iter_mut().for_each(|grid| grid.members.clear());
    for (i, b) in boxes.iter().enumerate() {
        let side = b.longest_side();
        let level = (0..).find(|&l| usual << l >= side).unwrap_or(0) as usize;
        if grids.len() <= level {
            grids.resize_with(level + 1, Grid::default);
        }
        grids[level].members.push(i as u32);
    }
    for (level, grid) in grids.iter_mut().enumerate().filter(|(_, grid)| !grid.members.is_empty()) {
        grid.fill(boxes, usual << level, filling);
    }
    for (g, grid) in grids.iter().enumerate() {
        parts.gather(grid.members.len(), TASK, true, pairs, |range, pairs| {
            pairs.reserve(8 * range.len());
            for &i in &grid.members[range] {
                let bounds = &boxes[i as usize];
                let cell = grid.cell_of(bounds.center()).map(|c| c as u32);
                grid.overlapping(bounds, Some(cell), |other| {
                    if (other.cell != cell || other.index > i) && wanted(i, other.index) {
                        pairs.push((i, other.index));
                    }
                });
                for bigger in grids[g + 1..].iter().filter(|grid| !grid.members.is_empty()) {
                    bigger.overlapping(bounds, None, |other| {
                        if wanted(i, other.index) {
                            pairs.push((i, other.index));
                        }
                    });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut u64, bound: i64) -> i64 {
        *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((*state >> 33) % bound as u64) as i64
    }

    /// `count` boxes with corners within `spread` of the origin and sides
    /// up to `side`; one in fifty is up to 40 times as long along one axis,
    /// and with `strays` one in a hundred is anywhere in the world.
    fn boxes(count: usize, spread: [i64; 3], side: i64, strays: bool, seed: &mut u64) -> Vec<CoarseBox> {
        (0..count)
            .map(|i| {
                let far = strays && i % 100 == 7;
                let lo = spread.map(|s| {
                    let reach = if far { i64::from(i32::MAX) } else { s };
                    next(seed, 2 * reach) - reach
                });
                let mut size = [0; 3].map(|_: i64| next(seed, side) + 1);
                if i % 50 == 3 {
                    size[i % 3] *= 40;
                }
                CoarseBox::around(lo, [0, 1, 2].map(|a| lo[a] + size[a]))
            })
            .collect()
    }

    /// With new memory, and with that of the check before.
    fn check(boxes: &[CoarseBox], what: &str) -> usize {
        thread_local!(static KEPT: std::cell::RefCell<PairMemory> = std::cell::RefCell::default());
        let (mut fresh, mut kept) = (Vec::new(), vec![(9, 9)]);
        overlapping_pairs(boxes, |_, _| true, &mut PairMemory::default(), &mut fresh);
        KEPT.with_borrow_mut(|memory| overlapping_pairs(boxes, |_, _| true, memory, &mut kept));
        assert!(fresh == kept, "{what}: what was in the memory made a difference");
        let mut found: Vec<_> = fresh.into_iter().map(|(a, b)| (a.min(b), a.max(b))).collect();
        found.sort_unstable();
        let mut expected = Vec::new();
        for (i, a) in boxes.iter().enumerate() {
            for (j, b) in boxes.iter().enumerate().skip(i + 1) {
                if a.overlaps(b) {
                    expected.push((i as u32, j as u32));
                }
            }
        }
        assert!(found == expected, "{what}: {} pairs found, {} expected", found.len(), expected.len());
        expected.len()
    }

    /// Dense, flat, thin and scattered worlds, with sizes that need several
    /// grids and worlds too wide for a plain table of cells.
    #[test]
    fn every_overlapping_pair_is_found_exactly_once() {
        let mut seed = 5;
        let mut pairs = 0;
        for (spread, side) in [
            ([20_000; 3], 3_000),
            ([60_000, 500, 60_000], 3_000),
            ([1_000_000, 100, 100], 5_000),
            ([3_000; 3], 60),
            ([300_000; 3], 20_000),
            ([2_000; 3], 4_000),
        ] {
            for strays in [false, true] {
                let what = format!("spread {spread:?}, sides to {side}, strays {strays}");
                pairs += check(&boxes(700, spread, side, strays, &mut seed), &what);
            }
        }
        assert!(pairs > 10_000, "only {pairs} pairs: the scenes test nothing");
    }

    /// Enough boxes for the grid to be filled in ranges.
    #[test]
    fn a_big_world_finds_every_pair_too() {
        let mut seed = 9;
        for (spread, strays) in [([25_000; 3], false), ([60_000, 2_000, 60_000], true)] {
            assert!(check(&boxes(MANY + 2_000, spread, 3_000, strays, &mut seed), &format!("spread {spread:?}")) > 1_000);
        }
    }

    #[test]
    fn the_ends_of_the_world_and_empty_worlds_are_fine() {
        assert_eq!(check(&[], "no box"), 0);
        let (lo, hi) = (i64::from(i32::MIN), i64::from(i32::MAX));
        let corner = |p: i64| CoarseBox::around([p - 1_000; 3], [p + 1_000; 3]);
        let everything = CoarseBox::around([2 * lo; 3], [2 * hi; 3]);
        assert_eq!(check(&[corner(lo), corner(hi), corner(lo + 900), corner(hi - 900), everything], "corners"), 6);
        // All in one place.
        assert_eq!(check(&[corner(0); 40], "one place"), 40 * 39 / 2);
    }
}
