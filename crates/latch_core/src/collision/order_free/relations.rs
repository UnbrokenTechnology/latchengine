//! Which pairs of grains may touch this tick.

use super::body::Body;
use super::link_groups::LinkGroups;
use crate::collision::capsule_distance::segment_distance_sq;
use crate::collision::vec3::offset;
use rayon::prelude::*;

/// The "may touch" relation of one tick: for every body, the bodies whose
/// path comes within the contact distance of its own path. Whether a pair is
/// in it depends on the two bodies' state at the start of the tick and
/// nothing else, so every server that holds both bodies agrees on it.
pub(crate) struct Relations {
    starts: Vec<u32>,
    others: Vec<u32>,
    /// Where the other body of each entry lists this one.
    mirror: Vec<u32>,
}

impl Relations {
    /// No pairs among `bodies` bodies.
    pub fn none(bodies: usize) -> Self {
        Self { starts: vec![0; bodies + 1], others: Vec::new(), mirror: Vec::new() }
    }

    /// Find all pairs whose surfaces come within `margin`, except linked
    /// ones. Two sleeping bodies are a pair too: one may be struck and hit
    /// the other within the tick.
    pub fn find(bodies: &[Body], links: &LinkGroups, margin: u32) -> Self {
        Self::from_pairs(bodies.len(), close_pairs(bodies, links, margin, false))
    }

    /// Pairs that could touch after their paths each move by a diameter.
    pub fn for_impacts(bodies: &[Body], links: &LinkGroups, margin: u32) -> Self {
        // Two extra units cover whole-unit writeback on both ends.
        Self::from_pairs(bodies.len(), close_pairs(bodies, links, margin.saturating_add(2), true))
    }

    fn from_pairs(bodies: usize, pairs: Vec<(u32, u32)>) -> Self {
        let mut starts = vec![0u32; bodies + 1];
        for &(a, b) in &pairs {
            starts[a as usize + 1] += 1;
            starts[b as usize + 1] += 1;
        }
        for i in 0..bodies {
            starts[i + 1] += starts[i];
        }
        let mut next = starts.clone();
        let mut others = vec![0u32; 2 * pairs.len()];
        let mut mirror = others.clone();
        for (a, b) in pairs {
            let slots = [next[a as usize], next[b as usize]];
            for (me, (slot, (other, theirs))) in [(a, (slots[0], (b, slots[1]))), (b, (slots[1], (a, slots[0])))] {
                others[slot as usize] = other;
                mirror[slot as usize] = theirs;
                next[me as usize] += 1;
            }
        }
        Self { starts, others, mirror }
    }

    /// Bodies related to body `i`, in no meaningful order.
    #[inline]
    pub fn of(&self, i: usize) -> &[u32] {
        &self.others[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    /// Index of body `i`'s first entry among those of all bodies.
    #[inline]
    pub fn first(&self, i: usize) -> usize {
        self.starts[i] as usize
    }

    /// Index of the entry for the same pair in the other body's list.
    #[inline]
    pub fn mirror(&self, entry: usize) -> usize {
        self.mirror[entry] as usize
    }

    pub fn pair_count(&self) -> u64 {
        self.others.len() as u64 / 2
    }

    /// Reorder every body's list with `next(bound)` in `0..bound`.
    #[cfg(test)]
    pub fn shuffle(&mut self, mut next: impl FnMut(usize) -> usize) {
        for w in self.starts.windows(2) {
            let list = &mut self.others[w[0] as usize..w[1] as usize];
            for i in (1..list.len()).rev() {
                let (a, b) = (i, next(i + 1));
                list.swap(a, b);
                let (a, b) = (w[0] as usize + a, w[0] as usize + b);
                self.mirror.swap(a, b);
                for entry in [a, b] {
                    let theirs = self.mirror[entry] as usize;
                    self.mirror[theirs] = entry as u32;
                }
            }
        }
    }
}

/// Centre distance up to which two bodies are related.
fn contact(a: &Body, b: &Body, margin: u32) -> f32 {
    reach(a, b) + margin as f32
}

/// Centre distance at which two spheres touch.
#[inline]
pub(crate) fn reach(a: &Body, b: &Body) -> f32 {
    (a.diameter as f32 + b.diameter as f32) * 0.5
}

/// A body's path box grown by its radius and half the margin (rounded up),
/// so two related bodies always have overlapping boxes.
#[derive(Clone, Copy)]
struct PathBox {
    lo: [i64; 3],
    hi: [i64; 3],
}

impl PathBox {
    fn new(body: &Body, margin: u32, impacts: bool) -> Self {
        let diameter = i64::from(body.diameter);
        let grow = (diameter + i64::from(margin) + 1) / 2 + if impacts { diameter } else { 0 };
        let end = |a: usize| i64::from(body.motion.pos[a]) + i64::from(body.disp[a]);
        Self {
            lo: [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).min(end(a)) - grow),
            hi: [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).max(end(a)) + grow),
        }
    }

    fn longest_side(&self) -> i64 {
        (0..3).map(|a| self.hi[a] - self.lo[a]).max().unwrap_or(0)
    }
}

type Cell = [i32; 3];

/// No body is entered in more than about this many grid cells along an axis.
const MOST_CELLS: i64 = 64;

/// Side of the grid's cells: twice the average body, so that most bodies are
/// in few cells and most cells hold few bodies, whatever the mix of sizes.
fn cell_size(bodies: &[Body], boxes: &[PathBox], margin: u32) -> i64 {
    let total: i64 = bodies.iter().map(|b| i64::from(b.diameter) + i64::from(margin)).sum();
    let average = total / bodies.len().max(1) as i64;
    let longest = boxes.iter().map(PathBox::longest_side).max().unwrap_or(0);
    (average * 2).max(longest / MOST_CELLS).max(1)
}

fn cell_of(point: [i64; 3], cell_size: i64) -> Cell {
    point.map(|v| v.div_euclid(cell_size) as i32)
}

/// Every body is entered in each grid cell its path box overlaps; a pair is
/// tested in the one cell holding the low corner of the two boxes' overlap.
/// So each pair is found exactly once, big and fast bodies need no special
/// case, and the grid cannot change which pairs are found.
fn close_pairs(bodies: &[Body], links: &LinkGroups, margin: u32, impacts: bool) -> Vec<(u32, u32)> {
    let boxes: Vec<PathBox> = bodies.par_iter().map(|b| PathBox::new(b, margin, impacts)).collect();
    let cell_size = cell_size(bodies, &boxes, margin);
    let mut entries: Vec<(Cell, u32)> = boxes
        .par_iter()
        .enumerate()
        .flat_map_iter(|(i, b)| {
            let (lo, hi) = (cell_of(b.lo, cell_size), cell_of(b.hi, cell_size));
            (lo[1]..=hi[1]).flat_map(move |y| {
                (lo[2]..=hi[2]).flat_map(move |z| (lo[0]..=hi[0]).map(move |x| ([y, z, x], i as u32)))
            })
        })
        .collect();
    entries.par_sort_unstable();
    entries
        .par_chunk_by(|a, b| a.0 == b.0)
        .flat_map_iter(|cell| {
            let [y, z, x] = cell[0].0;
            let here = [x, y, z];
            let boxes = &boxes;
            cell.iter().enumerate().flat_map(move |(k, &(_, i))| {
                cell[k + 1..].iter().filter_map(move |&(_, j)| {
                    let (a, b) = (&boxes[i as usize], &boxes[j as usize]);
                    let lo = [0, 1, 2].map(|c| a.lo[c].max(b.lo[c]));
                    if (0..3).any(|c| lo[c] > a.hi[c].min(b.hi[c])) || cell_of(lo, cell_size) != here {
                        return None;
                    }
                    let (a, b) = (&bodies[i as usize], &bodies[j as usize]);
                    (!(a.immovable && b.immovable)
                        && (impacts || paths_come_close(a, b, contact(a, b, margin)))
                        && !links.joins(i, j))
                    .then_some((i, j))
                })
            })
        })
        .collect()
}

/// The two paths come within `contact` of each other. Always computed from
/// the smaller key's side, so rounding cannot make the two sides disagree.
fn paths_come_close(a: &Body, b: &Body, contact: f32) -> bool {
    let (a, b) = if a.key <= b.key { (a, b) } else { (b, a) };
    let start = offset(a.motion.pos, b.motion.pos);
    segment_distance_sq(start, a.disp.map(|v| v as f32), b.disp.map(|v| v as f32)) <= contact * contact
}
