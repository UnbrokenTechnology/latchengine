//! Which pairs of grains may touch this tick.

use super::body::Body;
use super::link_groups::LinkGroups;
use super::memory::filled;
use super::pair_grid::{overlapping_pairs, CoarseBox, PairMemory};
use crate::collision::capsule_distance::segment_distance_sq;
use crate::collision::vec3::offset;
use rayon::prelude::*;

/// The "may touch" relation of one tick: for every body, the bodies whose
/// path comes within the contact distance of its own path. Whether a pair is
/// in it depends on the two bodies' state at the start of the tick and
/// nothing else, so every server that holds both bodies agrees on it.
///
/// Kept from tick to tick for its memory: `find` replaces all of it.
#[derive(Default)]
pub(crate) struct Relations {
    starts: Vec<u32>,
    others: Vec<u32>,
    /// Where the other body of each entry lists this one.
    mirror: Vec<u32>,
    boxes: Vec<CoarseBox>,
    pairs: Vec<(u32, u32)>,
    next: Vec<u32>,
    search: PairMemory,
}

impl Relations {
    /// Find all pairs whose surfaces come within `margin`, except linked
    /// ones. Two sleeping bodies are a pair too: one may be struck and hit
    /// the other within the tick.
    pub fn find(&mut self, bodies: &[Body], links: &LinkGroups, margin: u32) {
        let Self { starts, others, mirror, boxes, pairs, next, search } = self;
        close_pairs(bodies, links, margin, boxes, search, pairs);
        filled(starts, bodies.len() + 1, 0);
        for &(a, b) in &*pairs {
            starts[a as usize + 1] += 1;
            starts[b as usize + 1] += 1;
        }
        for i in 0..bodies.len() {
            starts[i + 1] += starts[i];
        }
        next.clone_from(starts);
        // Every entry is written below.
        others.resize(2 * pairs.len(), 0);
        mirror.resize(2 * pairs.len(), 0);
        for &(a, b) in &*pairs {
            let slots = [next[a as usize], next[b as usize]];
            for (me, (slot, (other, theirs))) in [(a, (slots[0], (b, slots[1]))), (b, (slots[1], (a, slots[0])))] {
                others[slot as usize] = other;
                mirror[slot as usize] = theirs;
                next[me as usize] += 1;
            }
        }
    }

    #[cfg(test)]
    pub fn of_bodies(bodies: &[Body], links: &LinkGroups, margin: u32) -> Self {
        let mut relations = Self::default();
        relations.find(bodies, links, margin);
        relations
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

    /// The other body of an entry.
    #[inline]
    pub fn other(&self, entry: usize) -> u32 {
        self.others[entry]
    }

    /// Index of the entry for the same pair in the other body's list.
    #[inline]
    pub fn mirror(&self, entry: usize) -> usize {
        self.mirror[entry] as usize
    }

    pub fn pair_count(&self) -> u64 {
        self.others.len() as u64 / 2
    }

    #[cfg(test)]
    pub fn scribble(&mut self) {
        let Self { starts, others, mirror, boxes, pairs, next, search } = self;
        [starts, others, mirror, next].into_iter().for_each(|list| *list = vec![4; 9]);
        *boxes = vec![CoarseBox::default(); 5];
        *pairs = vec![(1, 0); 5];
        search.scribble();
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

/// Center distance up to which two bodies are related.
fn contact(a: &Body, b: &Body, margin: u32) -> f32 {
    reach(a, b) + margin as f32
}

/// Center distance at which two spheres touch.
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
    fn new(body: &Body, margin: u32) -> Self {
        let grow = (i64::from(body.diameter) + i64::from(margin) + 1) / 2;
        let end = |a: usize| i64::from(body.motion.pos[a]) + i64::from(body.disp[a]);
        Self {
            lo: [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).min(end(a)) - grow),
            hi: [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).max(end(a)) + grow),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|a| self.lo[a] <= other.hi[a] && other.lo[a] <= self.hi[a])
    }
}

/// The grid only proposes pairs; which of them are related is decided here,
/// from the two bodies alone. The exact boxes are part of that: rounding in
/// `paths_come_close` could let in a pair whose boxes just miss each other.
fn close_pairs(bodies: &[Body], links: &LinkGroups, margin: u32, boxes: &mut Vec<CoarseBox>, search: &mut PairMemory, pairs: &mut Vec<(u32, u32)>) {
    let coarse = |b: &Body| {
        let PathBox { lo, hi } = PathBox::new(b, margin);
        CoarseBox::around(lo, hi)
    };
    bodies.par_iter().with_min_len(1_024).map(coarse).collect_into_vec(boxes);
    let related = |i: u32, j: u32| {
        let (a, b) = (&bodies[i as usize], &bodies[j as usize]);
        !(a.immovable && b.immovable)
            && PathBox::new(a, margin).overlaps(&PathBox::new(b, margin))
            && paths_come_close(a, b, contact(a, b, margin))
            && !links.joins(i, j)
    };
    overlapping_pairs(boxes, related, search, pairs);
}

/// The two paths come within `contact` of each other. Always computed from
/// the smaller key's side, so rounding cannot make the two sides disagree.
fn paths_come_close(a: &Body, b: &Body, contact: f32) -> bool {
    let (a, b) = if a.key <= b.key { (a, b) } else { (b, a) };
    let start = offset(a.motion.pos, b.motion.pos);
    segment_distance_sq(start, a.disp.map(|v| v as f32), b.disp.map(|v| v as f32)) <= contact * contact
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{BoxWalls, GrainMotion, SleepParams, SphereBody, SphereParams};

    fn next(state: &mut u64, bound: i32) -> i32 {
        *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((*state >> 33) % bound as u64) as i32
    }

    /// Whatever the grid does, exactly the pairs of the definition are
    /// related, and each entry names its counterpart.
    #[test]
    fn exactly_the_pairs_whose_paths_come_close_are_related() {
        const MARGIN: u32 = 500;
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0, -50, 0],
            contact_margin: MARGIN as i32,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::OFF,
        };
        let links = LinkGroups::default();
        let mut seed = 11;
        for (room, fastest) in [(16_000, 100), (16_000, 30_000), (60_000, 3_000), (2_000_000, 30_000)] {
            let bodies: Vec<Body> = (0..600)
                .map(|i| {
                    let pos = [0; 3].map(|_: i32| next(&mut seed, room) - room / 2);
                    let vel = [0; 3].map(|_: i32| (next(&mut seed, 2 * fastest) - fastest) as i16);
                    let diameter = [2_000, 2_000, 700, 9_000][i % 4];
                    let mass = if i % 9 == 0 { SphereBody::IMMOVABLE } else { 1 };
                    Body::new(i as u64, GrainMotion { pos, vel, ..GrainMotion::default() }, SphereBody { diameter, mass }, false, &params)
                })
                .collect();
            let relations = Relations::of_bodies(&bodies, &links, MARGIN);
            for (i, a) in bodies.iter().enumerate() {
                let mut found = relations.of(i).to_vec();
                found.sort_unstable();
                let related = |b: &Body| {
                    !(a.immovable && b.immovable)
                        && PathBox::new(a, MARGIN).overlaps(&PathBox::new(b, MARGIN))
                        && paths_come_close(a, b, contact(a, b, MARGIN))
                };
                let expected: Vec<u32> = (0..bodies.len()).filter(|&j| j != i && related(&bodies[j])).map(|j| j as u32).collect();
                assert_eq!(found, expected, "body {i}, room {room}, speed {fastest}");
                for (k, &j) in relations.of(i).iter().enumerate() {
                    let entry = relations.first(i) + k;
                    let theirs = relations.mirror(entry);
                    assert_eq!(relations.mirror(theirs), entry);
                    assert_eq!(relations.of(j as usize)[theirs - relations.first(j as usize)], i as u32);
                }
            }
        }
    }
}
