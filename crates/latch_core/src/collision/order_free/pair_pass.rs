//! One visit per pair and pass: the contact of two bodies is worked out
//! once, and each body is left its share.
//!
//! Seen from its two bodies a relation gives mirrored numbers: the same
//! moment of touching, the same missing distance, opposite normals (every
//! rounding in `fixed` is symmetric, `f(-v) == -f(v)`). So one visit can
//! serve both, and the results are those of two visits to the last bit;
//! `solver::relax_from_one_side` (tests) still works out every pair from
//! both sides and must agree.
//!
//! [`PairTable`] holds what no pass changes; [`Found`] is what one pass
//! leaves for the two bodies, which then only add up (`solver::relax`).
//!
//! Memory: a pass reads and writes these records once per pair, so they are
//! kept small, and what a pair that does nothing needs (its bodies, its
//! flags) lies apart from the rest: a pile asleep touches 12 bytes per pair
//! of the table and writes 2. The vectors are kept from tick to tick
//! ([`PassMemory`]): fresh memory for them every tick cost more than the
//! passes of a pile asleep.

use super::body::Body;
use super::light_body::{is_light_for, Press};
use super::pair_push::{capped, first_pushes, height, Wish, END_STEP, PUSH, PUSH_BITS, SPLIT_BITS};
use super::record::{place_mass, seen, Mark};
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::fallback_normal::fallback_normal;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::fixed::{add, along, along_by, dot, length_and_unit, offset, part, ratio, scale, sub, unit, Fixed3, ONE, UNIT, UNIT_BITS};
use rayon::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

/// Pairs per parallel task (only scheduling, never the result).
const TASK: usize = 1024;

/// In an entry's reference: the body is the pair's second.
const SECOND: u32 = 1 << 31;

// What no pass changes about one body of a pair (`Head::flags`, the second
// body's eight bits higher).
const IMMOVABLE: u16 = 1;
const ASLEEP: u16 = 1 << 1;
const STILL: u16 = 1 << 2;
/// Begins the tick supported or still.
const HELD: u16 = 1 << 3;
/// Much lighter than the other: it works out the push (see `light_body`).
const LIGHT: u16 = 1 << 4;
/// Both begin the tick asleep: the pair acts only if one is struck, and its
/// numbers are worked out then, not kept in the table.
const BOTH_ASLEEP: u16 = ASLEEP | ASLEEP << 8;

/// A relation: its two bodies, and what no pass changes about them. The
/// first body is the one whose list has the pair first.
#[derive(Clone, Copy, Debug)]
struct Head {
    bodies: [u32; 2],
    flags: u16,
}

/// The numbers of a relation that stay the same in every pass of the tick.
///
/// Range of the 32-bit fields: a share is a `ratio`, from 0 to `UNIT`
/// (2^30); a first guess is `first_pushes`, at most 2^29 (see there).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shape {
    /// Centre distance at which the two touch.
    reach: i64,
    /// The first body's stored start minus the second's.
    apart: Fixed3,
    /// Each body's share of a correction of places if neither is above the
    /// other, by the capped masses, and of momentum, by the true ones.
    placing: [i32; 2],
    momentum: [i32; 2],
    /// Relations assumed to push each body in the first pass.
    first_pushes: [i32; 2],
}

// What one pass found (the flags of a pair in `Found`).
const START: u16 = 1;
const END_TOUCH: u16 = 1 << 1;
const END_PUSH: u16 = 1 << 2;
const OFF_TOUCH: u16 = 1 << 3;
const OFF_PUSH: u16 = 1 << 4;
// Per body, the second's four bits higher than the first's.
const SIDE: u32 = 8;
/// The relation acts on this body in this pass.
const TAKES_PART: u16 = 1;
const FIXED: u16 = 1 << 1;
/// This body is the light one and works out the push on its momentum.
const WORKS_OUT: u16 = 1 << 2;
/// This body takes the push the light one left a pass earlier.
const TAKES_PRESS: u16 = 1 << 3;

/// What one pass leaves of a relation that acts for its two bodies. Normals
/// point from the second body to the first.
///
/// Range of the 32-bit fields: a moment is from 0 to `UNIT` (2^30), and no
/// coordinate of a unit vector is beyond `UNIT` by more than its rounding
/// (`fixed::tests::unit_vectors_have_length_one_at_every_size`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PairOut {
    /// Moment up to which the bodies may travel in this pass (see `relax`).
    until: i32,
    /// Moves the starts out of an overlap: the normal and each body's part.
    start: [i32; 3],
    /// Moves the places where the bodies end the tick.
    end: [i32; 3],
    start_far: [i64; 2],
    end_far: [i64; 2],
    /// The push on each body's momentum, with friction in the last pass.
    off: [Fixed3; 2],
}

/// A unit vector in 32 bits (see [`PairOut`]).
#[inline]
fn narrow(normal: Fixed3) -> [i32; 3] {
    debug_assert!(normal.iter().all(|c| c.abs() <= UNIT + 4));
    normal.map(|c| c as i32)
}

/// What one pass left of every relation.
#[derive(Default)]
pub(crate) struct Found {
    /// What was found, and which of the two bodies it acts on.
    flags: Vec<u16>,
    /// The rest, if it acts on one of them (left as it was otherwise).
    outs: Vec<PairOut>,
    /// Friction on the two bodies' places, in the last pass.
    rubs: Vec<Rubs>,
}

impl Found {
    /// Room for `pairs` records. What they hold from an earlier tick is
    /// never read: every pass writes all flags, and the rest of every pair
    /// that acts.
    fn resize(&mut self, pairs: usize) {
        self.flags.resize(pairs, 0);
        self.outs.resize(pairs, PairOut::default());
        self.rubs.resize(pairs, Rubs::default());
    }
}

/// Friction on the two bodies' places, in the last pass.
pub(crate) type Rubs = [Fixed3; 2];

/// The vectors the passes of one tick work in. They hold nothing from one
/// tick to the next but their memory.
#[derive(Default)]
pub(crate) struct PassMemory {
    pub pairs: PairTable,
    pub found: Found,
    /// What light bodies leave their heavier neighbours, by entry of
    /// `Relations`, before and after the pass.
    pub presses: [Vec<Press>; 2],
}

/// Memories not in use. A tick takes one and gives it back, so that a
/// world's ticks do not ask for fresh memory every time (which also has to
/// be cleared and mapped in, on one thread).
static SPARE: Mutex<Vec<PassMemory>> = Mutex::new(Vec::new());

/// Not more than this many are kept (worlds solved at the same time).
const MOST_SPARE: usize = 4;

impl PassMemory {
    pub fn take() -> Self {
        SPARE.lock().unwrap_or_else(PoisonError::into_inner).pop().unwrap_or_default()
    }

    pub fn give_back(self) {
        let mut spare = SPARE.lock().unwrap_or_else(PoisonError::into_inner);
        if spare.len() < MOST_SPARE {
            spare.push(self);
        }
    }
}

#[cfg(test)]
impl PassMemory {
    /// Memory for `pairs` pairs and `entries` entries, full of what no tick
    /// could leave there.
    pub fn garbage(pairs: usize, entries: usize) -> Self {
        let out = PairOut { until: -5, start: [i32::MAX; 3], end: [i32::MIN; 3], start_far: [i64::MAX / 4; 2], end_far: [-77_777_777; 2], off: [[1 << 50; 3]; 2] };
        let shape = Shape { reach: -1, apart: [i64::MAX / 4; 3], placing: [i32::MAX; 2], momentum: [-1; 2], first_pushes: [0; 2] };
        Self {
            pairs: PairTable {
                owners: vec![u32::MAX; pairs],
                heads: vec![Head { bodies: [u32::MAX; 2], flags: u16::MAX }; pairs],
                shapes: vec![shape; pairs],
                refs: (0..entries).map(|_| AtomicU32::new(u32::MAX)).collect(),
                among_sleepers: vec![true; pairs],
                asleep: vec![true; pairs],
                with_sleepers: true,
            },
            found: Found { flags: vec![u16::MAX; pairs], outs: vec![out; pairs], rubs: vec![[[1 << 40; 3]; 2]; pairs] },
            presses: [vec![Press::GARBAGE; entries], vec![Press::GARBAGE; entries]],
        }
    }
}

/// The press arrays for `entries` entries: the first all empty, the second
/// with whatever it held (a pass writes all of it before it is read).
pub(crate) fn empty_presses(presses: &mut [Vec<Press>; 2], entries: usize) -> (&mut Vec<Press>, &mut Vec<Press>) {
    let [before, after] = presses;
    before.truncate(entries);
    before.par_iter_mut().with_min_len(4 * TASK).for_each(|press| *press = Press::default());
    before.resize(entries, Press::default());
    after.resize(entries, Press::default());
    (before, after)
}

/// What a relation leaves one of its bodies.
#[derive(Clone, Copy)]
pub(crate) struct Share<'a> {
    flags: u16,
    out: &'a PairOut,
    rubs: &'a Rubs,
    side: usize,
}

impl Share<'_> {
    #[inline]
    fn has(&self, flag: u16) -> bool {
        self.flags >> (SIDE + 4 * self.side as u32) & flag != 0
    }

    #[inline]
    fn found(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }

    #[inline]
    fn toward(&self, normal: [i32; 3]) -> Fixed3 {
        let sign = 1 - 2 * self.side as i64;
        normal.map(|c| sign * i64::from(c))
    }

    #[inline]
    pub fn takes_part(&self) -> bool {
        self.has(TAKES_PART)
    }

    /// Whether this body, and the other, cannot be pushed in this pass.
    #[inline]
    pub fn fixed(&self) -> [bool; 2] {
        [self.has(FIXED), self.flags >> (SIDE + 4 * (1 - self.side as u32)) & FIXED != 0]
    }

    #[inline]
    pub fn works_out(&self) -> bool {
        self.has(WORKS_OUT)
    }

    #[inline]
    pub fn takes_press(&self) -> bool {
        self.has(TAKES_PRESS)
    }

    #[inline]
    pub fn until(&self) -> i64 {
        i64::from(self.out.until)
    }

    #[inline]
    pub fn start(&self) -> Option<Wish> {
        self.found(START).then(|| Wish { normal: self.toward(self.out.start), far: self.out.start_far[self.side] })
    }

    #[inline]
    pub fn end(&self) -> Option<Wish> {
        self.found(END_PUSH).then(|| Wish { normal: self.toward(self.out.end), far: self.out.end_far[self.side] })
    }

    /// The two touch on the way to their places.
    #[inline]
    pub fn end_touches(&self) -> bool {
        self.found(END_TOUCH)
    }

    /// Friction on this body's place (nothing before the last pass).
    #[inline]
    pub fn rub(&self) -> Fixed3 {
        self.rubs[self.side]
    }

    /// The change of this body's momentum, as a displacement.
    #[inline]
    pub fn off(&self) -> Fixed3 {
        self.out.off[self.side]
    }

    #[inline]
    pub fn off_pushes(&self) -> bool {
        self.found(OFF_PUSH)
    }

    #[inline]
    pub fn off_touches(&self) -> bool {
        self.found(OFF_TOUCH)
    }
}

/// What a visit needs besides the pair and its two bodies' states.
#[derive(Clone, Copy)]
pub(crate) struct PassContext<'a> {
    pub bodies: &'a [Body],
    pub model: &'a ContactModel,
    /// A sleeper wakes when struck faster than this.
    pub wake_speed: i64,
    /// `SphereParams::contact_margin`.
    pub contact_margin: i32,
    /// The impact records, if any body holds a push.
    pub marks: Option<&'a [Mark]>,
    pub first: bool,
    pub last: bool,
    /// Some body is struck. While none is, two sleepers do nothing to each
    /// other and their pair is not looked at.
    pub any_struck: bool,
}

/// Every relation of the tick once, and where each body's list finds it.
#[derive(Default)]
pub(crate) struct PairTable {
    /// The entries that own a pair, in order: the pair's first body lists
    /// it there.
    owners: Vec<u32>,
    heads: Vec<Head>,
    shapes: Vec<Shape>,
    /// By entry of `Relations`: the pair, with [`SECOND`]. (Written once
    /// each, from all threads, when the table is built.)
    refs: Vec<AtomicU32>,
    /// By body: it sleeps, and so does every body it has a relation with.
    among_sleepers: Vec<bool>,
    /// By body: it sleeps.
    asleep: Vec<bool>,
    /// The pairs of two sleepers are in the table. While no body is
    /// struck they do nothing and are left out.
    with_sleepers: bool,
}

impl PairTable {
    /// The table of `scene`'s relations, in the memory of an earlier one.
    /// `with_sleepers`: also the pairs of two sleepers (needed as soon as
    /// some body is struck).
    pub fn build(&mut self, scene: Scene, with_sleepers: bool) {
        let Scene { bodies, relations, params, .. } = scene;
        let entries = relations.first(bodies.len());
        let Self { owners, heads, shapes, refs, among_sleepers, asleep, with_sleepers: has_sleepers } = self;
        *has_sleepers = with_sleepers;
        // Little to do stays on this thread: waking the others costs about
        // as much as a few thousand pairs.
        let few = entries + bodies.len() <= 16 * TASK;
        // Who sleeps, side by side: the steps below ask it of bodies all
        // over the tick.
        if few {
            asleep.clear();
            asleep.extend(bodies.iter().map(|body| body.asleep));
        } else {
            bodies.par_iter().with_min_len(4 * TASK).map(|body| body.asleep).collect_into_vec(asleep);
        }
        let asleep = &**asleep;
        let sleeps = |i: usize| asleep[i] && relations.of(i).iter().all(|&j| asleep[j as usize]);
        // An entry owns its pair if the other body's entry comes later.
        let ends = |e: u32| [relations.other(relations.mirror(e as usize)), relations.other(e as usize)];
        let owns = |e: &u32| (*e as usize) < relations.mirror(*e as usize) && (with_sleepers || !ends(*e).iter().all(|&i| asleep[i as usize]));
        owners.clear();
        if few {
            among_sleepers.clear();
            among_sleepers.extend((0..bodies.len()).map(sleeps));
            owners.extend((0..entries as u32).filter(owns));
        } else {
            (0..bodies.len()).into_par_iter().with_min_len(TASK).map(sleeps).collect_into_vec(among_sleepers);
            owners.par_extend((0..entries as u32).into_par_iter().with_min_len(TASK).filter(owns));
        }
        let head = |&e: &u32| Head::new(ends(e), bodies);
        let shape = |head: &Head| if head.flags & BOTH_ASLEEP == BOTH_ASLEEP { Shape::default() } else { Shape::new(head.bodies, bodies, params.contact_margin) };
        // The entries of pairs left out keep what they held: `left_out`
        // says which they are, and they are not read.
        refs.resize_with(entries, AtomicU32::default);
        let refs = &**refs;
        let refer = |(pair, &e): (usize, &u32)| {
            refs[e as usize].store(pair as u32, Ordering::Relaxed);
            refs[relations.mirror(e as usize)].store(pair as u32 | SECOND, Ordering::Relaxed);
        };
        heads.clear();
        shapes.clear();
        if owners.len() <= 8 * TASK {
            heads.extend(owners.iter().map(head));
            shapes.extend(heads.iter().map(shape));
            owners.iter().enumerate().for_each(refer);
        } else {
            owners.par_iter().with_min_len(TASK).map(head).collect_into_vec(heads);
            let both = |(pair, (owner, head)): (usize, (&u32, &Head))| {
                refer((pair, owner));
                shape(head)
            };
            owners.par_iter().zip(heads.par_iter()).with_min_len(TASK).enumerate().map(both).collect_into_vec(shapes);
        }
    }

    /// Whether the pairs of two sleepers are in the table.
    pub fn has_sleepers(&self) -> bool {
        self.with_sleepers
    }

    /// Whether the pair of bodies `i` and `j` was left out of the table:
    /// two sleepers, while no body is struck. It does nothing.
    #[inline]
    pub fn left_out(&self, i: usize, j: usize) -> bool {
        !self.with_sleepers && self.asleep[i] && self.asleep[j]
    }

    /// Whether body `i` sleeps among sleepers: until some body is struck,
    /// none of its relations does anything.
    #[inline]
    pub fn among_sleepers(&self, i: usize) -> bool {
        self.among_sleepers.get(i).copied().unwrap_or(false)
    }

    /// A table without pairs.
    pub fn clear(&mut self) {
        self.owners.clear();
        self.heads.clear();
        self.shapes.clear();
        self.refs.clear();
        self.among_sleepers.clear();
        self.asleep.clear();
        self.with_sleepers = true;
    }

    pub fn len(&self) -> usize {
        self.heads.len()
    }

    /// Visit every pair, from the bodies' `states` before the pass.
    pub fn visit_all(&self, states: &[PassState], cx: &PassContext, found: &mut Found) {
        found.resize(self.len());
        let Found { flags, outs, rubs } = found;
        let task = |(task, ((flags, outs), rubs)): (usize, Part)| {
            let pairs = self.heads[task * TASK..].iter().zip(&self.shapes[task * TASK..]);
            for (((head, shape), flags), (out, rub)) in pairs.zip(flags).zip(outs.iter_mut().zip(rubs)) {
                let [a, b] = head.bodies.map(|i| &states[i as usize]);
                let (found, left, rubbed) = head.visit(shape, a, b, cx);
                *flags = found;
                if found != 0 {
                    *out = left;
                    if cx.last {
                        *rub = rubbed;
                    }
                }
            }
        };
        // One task stays on this thread: waking others costs more.
        if self.len() <= TASK {
            flags.chunks_mut(TASK).zip(outs.chunks_mut(TASK)).zip(rubs.chunks_mut(TASK)).enumerate().for_each(task);
        } else {
            flags.par_chunks_mut(TASK).zip(outs.par_chunks_mut(TASK)).zip(rubs.par_chunks_mut(TASK)).enumerate().for_each(task);
        }
    }

    /// What the relation of `entry` leaves the body that lists it there.
    #[inline]
    pub fn share<'a>(&self, entry: usize, found: &'a Found) -> Share<'a> {
        let at = self.refs[entry].load(Ordering::Relaxed);
        let pair = (at & !SECOND) as usize;
        Share { flags: found.flags[pair], out: &found.outs[pair], rubs: &found.rubs[pair], side: (at >> 31) as usize }
    }
}

impl Shape {
    fn new(ends: [u32; 2], bodies: &[Body], margin: i32) -> Self {
        let [first, second] = ends.map(|i| &bodies[i as usize]);
        let place = [place_mass(first, second, margin), place_mass(second, first, margin)];
        Self {
            reach: reach(first, second),
            apart: offset(first.motion.pos, second.motion.pos),
            placing: own_shares([capped(place[1], place[0]), capped(place[0], place[1])]),
            momentum: own_shares([second.mass, first.mass]),
            first_pushes: [first_pushes(first, second) as i32, first_pushes(second, first) as i32],
        }
    }
}

/// `flag` if `on`.
#[inline]
fn when(on: bool, flag: u16) -> u16 {
    if on {
        flag
    } else {
        0
    }
}

/// One task's part of what a pass finds: flags, pushes and rubs.
type Part<'a> = ((&'a mut [u16], &'a mut [PairOut]), &'a mut [Rubs]);

/// Each body's share by its weight: the quotients `PairState::shares` took
/// in every pass.
///
/// Two equal weights below 2^30 give exactly half each without a division:
/// `ratio(w, 2w)` shifts nothing away below 2^31 and is `(w << 30) / 2w`
/// (`equal_weights_share_in_halves`).
#[inline]
fn own_shares(weights: [i64; 2]) -> [i32; 2] {
    if weights[0] == weights[1] && (1..1 << 30).contains(&weights[0]) {
        return [(UNIT / 2) as i32; 2];
    }
    let both = weights[0] + weights[1];
    weights.map(|weight| if both > 0 { ratio(weight, both) as i32 } else { 0 })
}

impl Head {
    fn new(ends: [u32; 2], bodies: &[Body]) -> Self {
        let [first, second] = ends.map(|i| &bodies[i as usize]);
        let flags = |body: &Body, other: &Body| {
            let still = body.is_still();
            when(body.immovable, IMMOVABLE)
                | when(body.asleep, ASLEEP)
                | when(still, STILL)
                | when(body.supported || still, HELD)
                | when(is_light_for(body, other), LIGHT)
        };
        Self { bodies: ends, flags: flags(first, second) | flags(second, first) << 8 }
    }

    #[inline]
    fn has(&self, side: usize, flag: u16) -> bool {
        self.flags >> (8 * side as u32) & flag != 0
    }

    /// The pass's result for both bodies, from their states before it:
    /// the flags (0 if the relation acts on neither), and the rest. What each
    /// body does with it is in `solver::relax`.
    #[inline]
    fn visit(&self, shape: &Shape, a: &PassState, b: &PassState, cx: &PassContext) -> (u16, PairOut, Rubs) {
        let mut out = PairOut { until: UNIT as i32, ..PairOut::default() };
        let mut rubs = Rubs::default();
        let mut flags = 0;
        // Two sleepers of which none is struck: nothing, without a look at
        // their states.
        if self.flags & BOTH_ASLEEP == BOTH_ASLEEP && !cx.any_struck {
            return (0, out, rubs);
        }
        let sleeps = [self.has(0, ASLEEP) && !a.struck, self.has(1, ASLEEP) && !b.struck];
        // An immovable body takes nothing; a sleeper nothing from another
        // that stays asleep or from what cannot move and does not. One that
        // was struck in this tick moves: the other must see its push, or
        // the struck one would give up momentum that nobody takes (#63).
        let stands = |s: usize| self.has(s, IMMOVABLE) && self.has(s, STILL);
        let mut takes_part = [0, 1].map(|s| !self.has(s, IMMOVABLE) && !(sleeps[s] && (sleeps[1 - s] || stands(1 - s))));
        if !(takes_part[0] || takes_part[1]) {
            return (0, out, rubs);
        }
        // The table has no numbers for two sleepers: one was struck.
        let made;
        let shape = if self.flags & BOTH_ASLEEP == BOTH_ASLEEP {
            made = Shape::new(self.bodies, cx.bodies, cx.contact_margin);
            &made
        } else {
            shape
        };
        let start = sub(add(shape.apart, a.shift), b.shift);
        let off = sub(a.off, b.off);
        let mut fixed = [0, 1].map(|s| self.has(s, IMMOVABLE) || sleeps[s]);
        // A sleeping body does not yield to what merely leans on it, but a
        // hit moves it at once: otherwise a pebble would stop a truck.
        if sleeps[0] || sleeps[1] {
            let strikes = self.strikes(start, off, shape.reach, cx);
            for s in 0..2 {
                if sleeps[s] {
                    takes_part[s] &= strikes;
                    fixed[s] = !strikes;
                }
            }
            if !(takes_part[0] || takes_part[1]) {
                return (0, out, rubs);
            }
        }
        let works_out = [0, 1].map(|s| self.has(s, LIGHT));
        let takes_press = [0, 1].map(|s| !works_out[s] && self.has(1 - s, LIGHT) && !fixed[1 - s]);
        for s in 0..2 {
            let side = when(takes_part[s], TAKES_PART) | when(fixed[s], FIXED) | when(works_out[s], WORKS_OUT) | when(takes_press[s], TAKES_PRESS);
            flags |= side << (SIDE + 4 * s as u32);
        }
        let model = cx.model;
        let sides = Sides { fixed, held: [a.held || self.has(0, HELD), b.held || self.has(1, HELD)], stopped: [a.stopped, b.stopped] };
        let pushes = |counted: [u32; 2]| {
            [0, 1].map(|s| if cx.first { i64::from(shape.first_pushes[s]) } else { i64::from(counted[s].max(1)) * PUSH })
        };
        let (placing, momentum) = (shape.placing.map(i64::from), shape.momentum.map(i64::from));
        let reach = shape.reach;
        // Overlapping at the start they touch at once, along the line of
        // their centres, whatever the motion. A pair overlapping at the
        // start may not get closer; removing that overlap is the job of the
        // start wishes.
        let overlap = reach * reach - dot(start, start);
        let (target, at_start) = if overlap >= 0 {
            let (length, normal) = length_and_unit(start).unwrap_or_else(|| (0, self.fallback(cx)));
            (length, Some(Touch { time: 0, normal, up: height(model, normal) }))
        } else {
            (reach, None)
        };
        if overlap > 0 {
            let Touch { normal, up, .. } = at_start.unwrap_or_default();
            let mine = sides.shares(placing, up);
            flags |= START;
            out.start = narrow(normal);
            out.start_far = mine.map(|mine| part(reach - target, mine));
        }
        // Where the two bodies end up, and what momentum they keep, are
        // solved side by side from the same relation (see `PairState`).
        let end = sub(sub(a.end, a.shift), sub(b.end, b.shift));
        let end_touch = self.touch(start, end, reach, at_start, cx);
        // How much closer than touching they would end along the normal,
        // and the height of the first above the second if one rests on the
        // other.
        let mut end_contact = (0, 0);
        if let Some(Touch { time, normal, up }) = end_touch {
            let resting = sides.resting_height(end, up, model);
            let mine = sides.shares(placing, resting);
            let error = target - along(add(start, end), normal);
            end_contact = (error, resting);
            flags |= END_TOUCH;
            // A correction across the free path can run out of room in
            // the envelope. Shorten travel along the path until the normal
            // error fits well inside the margin. Later passes can then
            // finish the correction. Reserve the final pass for friction.
            let margin = i64::from(cx.contact_margin.max(0)) * ONE;
            if !cx.last && error > margin {
                let remaining = ratio(margin, 2 * error);
                out.until = (time + part(UNIT - time, remaining)) as i32;
            }
            if error > 0 {
                flags |= END_PUSH;
                out.end = narrow(normal);
                out.end_far = mine.map(|mine| part(error, part(mine, END_STEP)));
            }
            if cx.last {
                rubs = rub(end, normal, mine, split(mine, pushes([a.end_pushes, b.end_pushes])), model);
            }
        }
        // The momentum of a pair with a much lighter body is worked out by
        // that body (`light_body`); only friction is left here.
        let pushed = [0, 1].map(|s| takes_part[s] && !works_out[s] && !takes_press[s]);
        if !(cx.last || pushed[0] || pushed[1]) {
            return (flags, out, rubs);
        }
        // The same motion touches at the same moment and place, as deep
        // and as much at rest: nothing of it is worked out again.
        let same = off == end;
        let off_touch = if same { end_touch } else { self.touch(start, off, reach, at_start, cx) };
        if let Some(Touch { normal, up, .. }) = off_touch {
            let (error, resting) = if same { end_contact } else { (target - along(add(start, off), normal), sides.resting_height(off, up, model)) };
            // A push that one of the two holds for the other counts as
            // received already, as far as that leaves less to correct: a
            // record only makes a push smaller (see `record::seen` and
            // `PairState::touch_by_momentum`).
            let held = cx.marks.map_or([0; 3], |marks| seen(self.bodies[0] as usize, self.bodies[1] as usize, marks, cx.bodies, cx.contact_margin));
            let error = error + along(held, normal).min(0);
            let mine = sides.shares(momentum, resting);
            let split = split(mine, pushes([a.off_pushes, b.off_pushes]));
            flags |= OFF_TOUCH | when(error > 0, OFF_PUSH);
            // A body pushed by `n` relations at once would overshoot if each
            // acted alone, so each relation corrects `1 / (w·n + w'·n')` of
            // its error, `w` and `w'` being the two bodies' shares (mass
            // splitting, Tonge et al. 2012). Both bodies use the same
            // number, so a push and its counter-push stay equal.
            if error > 0 {
                if pushed[0] {
                    out.off[0] = along_by(normal, error, (mine[0] << SPLIT_BITS) / split);
                }
                if pushed[1] {
                    out.off[1] = along_by(normal, error, (mine[1] << SPLIT_BITS) / split).map(|c| -c);
                }
            }
            if cx.last {
                let rubbed = rub(off, normal, mine, split, model);
                out.off = [add(out.off[0], rubbed[0]), add(out.off[1], rubbed[1])];
            }
        }
        (flags, out, rubs)
    }

    /// How the two touch while the first moves by `motion` more than the
    /// second. `at_start`: they touch from the start.
    #[inline(always)]
    fn touch(&self, start: Fixed3, motion: Fixed3, reach: i64, at_start: Option<Touch>, cx: &PassContext) -> Option<Touch> {
        if at_start.is_some() {
            return at_start;
        }
        let (time, at) = first_touch(start, motion, reach)?;
        let normal = self.unit(at, cx);
        Some(Touch { time, normal, up: height(cx.model, normal) })
    }

    /// The two meet during the tick with a closing normal speed above the
    /// waking speed. In particular, an overlapping pair can touch at time
    /// zero while sliding past or separating from each other.
    #[inline]
    fn strikes(&self, start: Fixed3, off: Fixed3, reach: i64, cx: &PassContext) -> bool {
        let speed = cx.wake_speed.abs();
        dot(off, off) > speed * speed && first_touch(start, off, reach).is_some_and(|(_, at)| along(off, self.unit(at, cx)) < -speed)
    }

    #[inline]
    fn unit(&self, v: Fixed3, cx: &PassContext) -> Fixed3 {
        unit(v).unwrap_or_else(|| self.fallback(cx))
    }

    #[cold]
    fn fallback(&self, cx: &PassContext) -> Fixed3 {
        let [a, b] = self.bodies.map(|i| cx.bodies[i as usize].key);
        fallback_normal(a, b)
    }
}

/// When two bodies first touch, and how.
#[derive(Clone, Copy, Default)]
struct Touch {
    time: i64,
    /// From the second body to the first.
    normal: Fixed3,
    /// How much the first is above the second along the normal (`height`).
    up: i64,
}

/// What a pass needs to know of the two bodies besides their motion.
struct Sides {
    fixed: [bool; 2],
    /// Something kept the body from falling in the previous pass.
    held: [bool; 2],
    /// The body's place is held up more than its momentum.
    stopped: [bool; 2],
}

impl Sides {
    /// Height `up` of the first body above the second (see `shares`) if one
    /// of them rests on the other, else 0.
    #[inline]
    fn resting_height(&self, motion: Fixed3, up: i64, model: &ContactModel) -> i64 {
        let (below, above) = if up > 0 { (1, 0) } else { (0, 1) };
        let resting = self.held[below] && (self.stopped[above] || dot(motion, motion) <= model.resting_sq);
        if resting { up } else { 0 }
    }

    /// Each body's share of a correction. `own`: the shares if neither is
    /// above the other. `height` (of the first above the second, -1 to 1 in
    /// 2^30ths) shifts the correction to the upper of two bodies resting on
    /// each other, whatever they weigh.
    #[inline]
    fn shares(&self, own: [i64; 2], height: i64) -> [i64; 2] {
        let share = |own: i64, height: i64| if height < 0 { part(own, UNIT + height) } else { own + part(UNIT - own, height) };
        match self.fixed {
            [false, false] => [share(own[0], height), share(own[1], -height)],
            [false, true] => [UNIT, 0],
            [true, false] => [0, UNIT],
            // Neither takes part.
            [true, true] => [0, 0],
        }
    }
}

/// The number of relations a correction is split over, in [`SPLIT_BITS`].
#[inline]
fn split(mine: [i64; 2], pushes: [i64; 2]) -> i64 {
    (mine[0] * pushes[0] + mine[1] * pushes[1]) >> (UNIT_BITS + PUSH_BITS - SPLIT_BITS)
}

/// What friction takes from each body's displacement, `motion` being the
/// first's minus the second's.
#[inline]
fn rub(motion: Fixed3, normal: Fixed3, mine: [i64; 2], split: i64, model: &ContactModel) -> Rubs {
    let tangent = sub(motion, scale(normal, along(motion, normal)));
    let most = (UNIT << SPLIT_BITS) / split.max(1);
    let friction = model.friction.min(most);
    [scale(tangent, -part(mine[0], friction)), scale(tangent, part(mine[1], friction))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{BoxWalls, GrainMotion, SleepParams, SphereBody, SphereParams};

    /// The short way for equal weights gives what the division gives, up to
    /// its bound; beyond it, and for unequal weights, the division is taken.
    #[test]
    fn equal_weights_share_in_halves() {
        for weight in [1, 2, 3, 999, 1 << 20, (1 << 30) - 2, (1 << 30) - 1] {
            assert_eq!(ratio(weight, 2 * weight), UNIT / 2, "{weight}");
            assert_eq!(own_shares([weight; 2]), [(UNIT / 2) as i32; 2]);
        }
        for weight in [1 << 30, (1 << 30) + 1, i64::from(u32::MAX) - 1, i64::from(u32::MAX), 2 * i64::from(u32::MAX)] {
            assert_eq!(own_shares([weight; 2]), [ratio(weight, 2 * weight) as i32; 2], "{weight}");
        }
        assert_eq!(own_shares([1, 3]), [ratio(1, 4) as i32, ratio(3, 4) as i32]);
        assert_eq!(own_shares([0, 0]), [0, 0]);
    }

    /// What is stored in 32 bits fits them for the smallest and the biggest
    /// spheres and the least and greatest masses, and the records keep
    /// their sizes.
    #[test]
    fn narrow_fields_hold_the_extremes() {
        assert_eq!((size_of::<Head>(), size_of::<Shape>(), size_of::<PairOut>()), (12, 56, 112));
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0, -50, 0],
            contact_margin: 0,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::OFF,
        };
        let sizes = [1, 2, 1_999, SphereParams::LARGEST];
        let masses = [1, 2, 1_000_000, u32::MAX - 1, SphereBody::IMMOVABLE];
        let mut bodies = Vec::new();
        for (d, &diameter) in sizes.iter().enumerate() {
            for (m, &mass) in masses.iter().enumerate() {
                let motion = GrainMotion { pos: [i32::MIN + d as i32, 0, i32::MAX - m as i32], ..GrainMotion::default() };
                bodies.push(Body::new(bodies.len() as u64, motion, SphereBody { diameter, mass }, false, &params));
            }
        }
        for a in 0..bodies.len() as u32 {
            for b in 0..bodies.len() as u32 {
                let shape = Shape::new([a, b], &bodies, 500);
                let [first, second] = [a, b].map(|i| &bodies[i as usize]);
                // The wide numbers the narrow ones were cut from.
                let pushes = [first_pushes(first, second), first_pushes(second, first)];
                assert!(pushes.iter().all(|&p| (PUSH..=1 << 29).contains(&p)), "{pushes:?}");
                assert_eq!(shape.first_pushes.map(i64::from), pushes);
                let weights = [capped(second.mass, first.mass), capped(first.mass, second.mass)];
                let both = weights[0] + weights[1];
                assert_eq!(shape.placing.map(i64::from), weights.map(|w| ratio(w, both)));
                let both = first.mass + second.mass;
                assert_eq!(shape.momentum.map(i64::from), [ratio(second.mass, both), ratio(first.mass, both)]);
                assert!(shape.placing.iter().chain(&shape.momentum).all(|&share| (0..=UNIT).contains(&i64::from(share))));
            }
        }
        // A unit vector along any direction, also from the fallback.
        for v in [[1, 0, 0], [-1, 0, 0], [1, 1, 1], [-3, 4, 0], [(1 << 30) - 1; 3], [1, -(1 << 30) + 1, 1 << 29]] {
            let n = unit(v).unwrap();
            assert_eq!(narrow(n).map(i64::from), n);
        }
        let n = fallback_normal(3, u64::MAX);
        assert_eq!(narrow(n).map(i64::from), n);
    }
}
