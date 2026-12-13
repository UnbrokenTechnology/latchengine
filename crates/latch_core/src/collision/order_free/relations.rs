//! Which pairs of grains may touch this tick.

use super::body::Body;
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
}

impl Relations {
    /// No pairs among `bodies` bodies.
    pub fn none(bodies: usize) -> Self {
        Self { starts: vec![0; bodies + 1], others: Vec::new() }
    }

    /// Find all pairs within `contact`. Pairs of two sleeping bodies (which
    /// do nothing to each other) are listed only if `sleeping_pairs`.
    pub fn find(bodies: &[Body], contact: u32, sleeping_pairs: bool) -> Self {
        let pairs = close_pairs(bodies, contact, sleeping_pairs);
        let mut starts = vec![0u32; bodies.len() + 1];
        for &(a, b) in &pairs {
            starts[a as usize + 1] += 1;
            starts[b as usize + 1] += 1;
        }
        for i in 0..bodies.len() {
            starts[i + 1] += starts[i];
        }
        let mut next = starts.clone();
        let mut others = vec![0u32; 2 * pairs.len()];
        for (a, b) in pairs {
            for (me, other) in [(a, b), (b, a)] {
                let slot = &mut next[me as usize];
                others[*slot as usize] = other;
                *slot += 1;
            }
        }
        Self { starts, others }
    }

    /// Bodies related to body `i`, in no meaningful order.
    #[inline]
    pub fn of(&self, i: usize) -> &[u32] {
        &self.others[self.starts[i] as usize..self.starts[i + 1] as usize]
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
                list.swap(i, next(i + 1));
            }
        }
    }
}

/// A body's path box grown by half the contact distance (rounded up), so
/// two paths within the contact distance always have overlapping boxes.
#[derive(Clone, Copy)]
struct PathBox {
    lo: [i64; 3],
    hi: [i64; 3],
}

impl PathBox {
    fn new(body: &Body, contact: u32) -> Self {
        let grow = i64::from(contact.div_ceil(2));
        let end = |a: usize| i64::from(body.motion.pos[a]) + i64::from(body.disp[a]);
        Self {
            lo: [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).min(end(a)) - grow),
            hi: [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).max(end(a)) + grow),
        }
    }
}

type Cell = [i32; 3];

fn cell_of(point: [i64; 3], cell_size: i64) -> Cell {
    point.map(|v| v.div_euclid(cell_size) as i32)
}

/// Every body is entered in each grid cell its path box overlaps; a pair is
/// tested in the one cell holding the low corner of the two boxes' overlap.
/// So each pair is found exactly once, fast bodies need no special case, and
/// the grid cannot change which pairs are found.
fn close_pairs(bodies: &[Body], contact: u32, sleeping_pairs: bool) -> Vec<(u32, u32)> {
    let cell_size = i64::from(contact) * 2;
    let boxes: Vec<PathBox> = bodies.par_iter().map(|b| PathBox::new(b, contact)).collect();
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
                    let wanted = sleeping_pairs || !(a.asleep && b.asleep);
                    (wanted && paths_come_close(a, b, contact)).then_some((i, j))
                })
            })
        })
        .collect()
}

/// The two paths come within `contact` of each other. Always computed from
/// the smaller key's side, so rounding cannot make the two sides disagree.
fn paths_come_close(a: &Body, b: &Body, contact: u32) -> bool {
    let (a, b) = if a.key <= b.key { (a, b) } else { (b, a) };
    let contact = contact as f32;
    let start = offset(a.motion.pos, b.motion.pos);
    segment_distance_sq(start, a.disp.map(|v| v as f32), b.disp.map(|v| v as f32)) <= contact * contact
}
