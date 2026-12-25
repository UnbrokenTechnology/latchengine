//! One visit per pair and pass: the contact of two bodies is worked out
//! once, and each body is left its share.
//!
//! Seen from its two bodies a relation gives mirrored numbers: the same
//! moment of touching, the same missing distance, opposite normals (floating
//! point rounds `v` and `-v` alike, and so does `fixed`). So one visit can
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
use super::fixed::{add, sub, to_f32, to_fixed, Fixed3};
use super::light_body::{is_light_for, Press};
use super::pair_push::{capped, first_pushes, height, Wish, END_STEP};
use super::relations::reach;
use super::solver::{start_offset, PassState, Scene};
use crate::collision::fallback_normal::fallback_normal;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{self, dot, scale};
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
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shape {
    /// Center distance at which the two touch.
    reach: f32,
    /// The first body's stored start minus the second's.
    apart: Fixed3,
    /// Each body's share of a correction of places if neither is above the
    /// other, by the capped masses, and of momentum, by the true ones.
    placing: [f32; 2],
    momentum: [f32; 2],
    /// Relations assumed to push each body in the first pass.
    first_pushes: [f32; 2],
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
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PairOut {
    /// Moment up to which the bodies may travel in this pass (see `relax`).
    until: f32,
    /// Moves the starts out of an overlap: the normal and each body's part.
    start: [f32; 3],
    /// Moves the places where the bodies end the tick.
    end: [f32; 3],
    start_far: [f32; 2],
    end_far: [f32; 2],
    /// The push on each body's momentum, with friction in the last pass.
    off: [Fixed3; 2],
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
    /// What light bodies leave their heavier neighbors, by entry of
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
        let out = PairOut { until: -5.0, start: [f32::MAX; 3], end: [f32::MIN; 3], start_far: [1e30; 2], end_far: [-77_777_777.0; 2], off: [[1 << 50; 3]; 2] };
        let shape = Shape { reach: -1.0, apart: [i64::MAX / 4; 3], placing: [f32::MAX; 2], momentum: [-1.0; 2], first_pushes: [0.0; 2] };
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
    fn toward(&self, normal: [f32; 3]) -> [f32; 3] {
        if self.side == 0 { normal } else { normal.map(|c| -c) }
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
    pub fn until(&self) -> f32 {
        self.out.until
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
    pub wake_speed: f32,
    pub margin: f32,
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
        let Scene { bodies, relations, .. } = scene;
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
        let shape = |head: &Head| if head.flags & BOTH_ASLEEP == BOTH_ASLEEP { Shape::default() } else { Shape::new(head.bodies, bodies) };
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
    fn new(ends: [u32; 2], bodies: &[Body]) -> Self {
        let [first, second] = ends.map(|i| &bodies[i as usize]);
        Self {
            reach: reach(first, second),
            apart: start_offset(first, second),
            placing: own_shares([capped(second.mass, first.mass), capped(first.mass, second.mass)]),
            momentum: own_shares([second.mass, first.mass]),
            first_pushes: [first_pushes(first, second), first_pushes(second, first)],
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

/// Each body's share by its weight, as in `PairState::shares`.
#[inline]
fn own_shares(weights: [f32; 2]) -> [f32; 2] {
    let both = weights[0] + weights[1];
    weights.map(|weight| weight / both)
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
        let mut out = PairOut { until: 1.0, ..PairOut::default() };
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
        // the struck one would give up momentum that nobody takes.
        let stands = |s: usize| self.has(s, IMMOVABLE) && self.has(s, STILL);
        let mut takes_part = [0, 1].map(|s| !self.has(s, IMMOVABLE) && !(sleeps[s] && (sleeps[1 - s] || stands(1 - s))));
        if !(takes_part[0] || takes_part[1]) {
            return (0, out, rubs);
        }
        // The table has no numbers for two sleepers: one was struck.
        let made;
        let shape = if self.flags & BOTH_ASLEEP == BOTH_ASLEEP {
            made = Shape::new(self.bodies, cx.bodies);
            &made
        } else {
            shape
        };
        let start = to_f32(sub(add(shape.apart, a.shift), b.shift));
        let off = to_f32(sub(a.off, b.off));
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
        let pushes = |counted: [u32; 2]| if cx.first { shape.first_pushes } else { counted.map(|n| (n as f32).max(1.0)) };
        let reach = shape.reach;
        // A pair overlapping at the start may not get closer; removing that
        // overlap is the job of the start wishes.
        let dist_sq = dot(start, start);
        let distance = dist_sq.sqrt();
        let target = reach.min(distance);
        // Overlapping at the start they touch at once, along the line of
        // their centers, whatever the motion.
        let at_start = (dist_sq < reach * reach).then(|| self.touching(0.0, start, cx));
        if let Some(Touch { normal, up, .. }) = at_start {
            let mine = sides.shares(shape.placing, up);
            flags |= START;
            out.start = normal;
            out.start_far = mine.map(|mine| (reach - distance) * mine);
        }
        // Where the two bodies end up, and what momentum they keep, are
        // solved side by side from the same relation (see `PairState`).
        let end = to_f32(sub(sub(a.end, a.shift), sub(b.end, b.shift)));
        let end_touch = self.touch(start, end, reach, at_start, cx);
        // How much closer than touching they would end along the normal,
        // and the height of the first above the second if one rests on the
        // other.
        let mut end_contact = (0.0, 0.0);
        if let Some(Touch { time, normal, up }) = end_touch {
            let resting = sides.resting_height(end, up, model);
            let mine = sides.shares(shape.placing, resting);
            let error = target - dot(vec3::add(start, end), normal);
            end_contact = (error, resting);
            flags |= END_TOUCH;
            // A correction across the free path can run out of room in
            // the envelope. Shorten travel along the path until the normal
            // error fits well inside the margin. Later passes can then
            // finish the correction. Reserve the final pass for friction.
            if !cx.last && error > cx.margin {
                let remaining = 0.5 * cx.margin / error;
                out.until = time + (1.0 - time) * remaining;
            }
            if error > 0.0 {
                flags |= END_PUSH;
                out.end = normal;
                out.end_far = mine.map(|mine| error * mine * END_STEP);
            }
            if cx.last {
                rubs = rub(end, normal, mine, split(mine, pushes([a.end_pushes, b.end_pushes])), model).map(to_fixed);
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
            let (error, resting) = if same {
                end_contact
            } else {
                (target - dot(vec3::add(start, off), normal), sides.resting_height(off, up, model))
            };
            let mine = sides.shares(shape.momentum, resting);
            let split = split(mine, pushes([a.off_pushes, b.off_pushes]));
            flags |= OFF_TOUCH | when(error > 0.0, OFF_PUSH);
            // A body pushed by `n` relations at once would overshoot if each
            // acted alone, so each relation corrects `1 / (w·n + w'·n')` of
            // its error, `w` and `w'` being the two bodies' shares (mass
            // splitting, Tonge et al. 2012). Both bodies use the same
            // number, so a push and its counter-push stay equal.
            let mut push = [[0.0; 3]; 2];
            if error > 0.0 {
                for s in 0..2 {
                    if pushed[s] {
                        let far = error * mine[s] / split;
                        push[s] = scale(normal, if s == 0 { far } else { -far });
                    }
                }
            }
            if cx.last {
                // Rounded once, together with the push.
                let rubbed = rub(off, normal, mine, split, model);
                push = [vec3::add(push[0], rubbed[0]), vec3::add(push[1], rubbed[1])];
            }
            out.off = push.map(to_fixed);
        }
        (flags, out, rubs)
    }

    /// The two touching at `time`, their centers `at` apart.
    #[inline]
    fn touching(&self, time: f32, at: [f32; 3], cx: &PassContext) -> Touch {
        let normal = self.unit(at, cx);
        Touch { time, normal, up: height(cx.model, normal) }
    }

    /// How the two touch while the first moves by `motion` more than the
    /// second. `at_start`: they touch from the start.
    #[inline(always)]
    fn touch(&self, start: [f32; 3], motion: [f32; 3], reach: f32, at_start: Option<Touch>, cx: &PassContext) -> Option<Touch> {
        if at_start.is_some() {
            return at_start;
        }
        let (time, at) = first_touch(start, motion, reach)?;
        Some(self.touching(time, at, cx))
    }

    /// The two meet during the tick with a closing normal speed above the
    /// waking speed. In particular, an overlapping pair can touch at time
    /// zero while sliding past or separating from each other.
    #[inline]
    fn strikes(&self, start: [f32; 3], off: [f32; 3], reach: f32, cx: &PassContext) -> bool {
        let speed = cx.wake_speed.abs();
        dot(off, off) > speed * speed && first_touch(start, off, reach).is_some_and(|(_, at)| dot(off, self.unit(at, cx)) < -speed)
    }

    #[inline]
    fn unit(&self, v: [f32; 3], cx: &PassContext) -> [f32; 3] {
        let len = dot(v, v).sqrt();
        if len > 1e-3 { scale(v, 1.0 / len) } else { self.fallback(cx) }
    }

    #[cold]
    fn fallback(&self, cx: &PassContext) -> [f32; 3] {
        let [a, b] = self.bodies.map(|i| cx.bodies[i as usize].key);
        fallback_normal(a, b)
    }
}

/// When two bodies first touch, and how.
#[derive(Clone, Copy)]
struct Touch {
    time: f32,
    /// From the second body to the first.
    normal: [f32; 3],
    /// How much the first is above the second along the normal (`height`).
    up: f32,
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
    fn resting_height(&self, motion: [f32; 3], up: f32, model: &ContactModel) -> f32 {
        let (below, above) = if up > 0.0 { (1, 0) } else { (0, 1) };
        let resting = self.held[below] && (self.stopped[above] || dot(motion, motion) <= model.resting_sq);
        if resting { up } else { 0.0 }
    }

    /// Each body's share of a correction. `own`: the shares if neither is
    /// above the other. `height` (of the first above the second, -1 to 1)
    /// shifts the correction to the upper of two bodies resting on each
    /// other, whatever they weigh.
    #[inline]
    fn shares(&self, own: [f32; 2], height: f32) -> [f32; 2] {
        let share = |own: f32, height: f32| if height < 0.0 { own * (1.0 + height) } else { own + (1.0 - own) * height };
        match self.fixed {
            [false, false] => [share(own[0], height), share(own[1], -height)],
            [false, true] => [1.0, 0.0],
            [true, false] => [0.0, 1.0],
            // Neither takes part.
            [true, true] => [0.0, 0.0],
        }
    }
}

/// The number of relations a correction is split over.
#[inline]
fn split(mine: [f32; 2], pushes: [f32; 2]) -> f32 {
    mine[0] * pushes[0] + mine[1] * pushes[1]
}

/// What friction takes from each body's displacement, `motion` being the
/// first's minus the second's.
#[inline]
fn rub(motion: [f32; 3], normal: [f32; 3], mine: [f32; 2], split: f32, model: &ContactModel) -> [[f32; 3]; 2] {
    let tangent = vec3::sub(motion, scale(normal, dot(motion, normal)));
    let friction = model.friction.min(1.0 / split);
    [scale(tangent, -mine[0] * friction), scale(tangent, mine[1] * friction)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pass reads and writes these once per pair: keep them small.
    #[test]
    fn the_records_of_a_pair_stay_small() {
        assert_eq!((size_of::<Head>(), size_of::<Shape>(), size_of::<PairOut>()), (12, 56, 96));
    }
}
