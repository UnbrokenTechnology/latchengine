//! One visit per pair and pass: the contact of two bodies is worked out
//! once, and each body is left its share.
//!
//! Seen from its two bodies a relation gives mirrored numbers: the same
//! moment of touching, the same missing distance, opposite normals (every
//! rounding in `fixed` is symmetric, `f(-v) == -f(v)`). So one visit can
//! serve both, and the results are those of two visits to the last bit;
//! `solver_reference` (tests) still visits every pair from both sides and
//! must agree.
//!
//! [`PairTable`] holds what no pass changes; [`PairOut`] is what one pass
//! leaves for the two bodies, which then only add up (`solver::relax`).

use super::body::Body;
use super::light_body::is_light_for;
use super::pair_push::{capped, first_pushes, height, Wish, END_STEP, PUSH, PUSH_BITS, SPLIT_BITS};
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::fallback_normal::fallback_normal;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::fixed::{add, along, along_by, dot, length_and_unit, offset, part, ratio, scale, sub, unit, Fixed3, UNIT, UNIT_BITS};
use rayon::prelude::*;

/// Pairs per parallel task (only scheduling, never the result).
const TASK: usize = 1024;

/// In an entry's reference: the body is the pair's second.
const SECOND: u32 = 1 << 31;

// What no pass changes about one body of a pair (`Pair::flags`, the second
// body's eight bits higher).
const IMMOVABLE: u16 = 1;
const ASLEEP: u16 = 1 << 1;
const STILL: u16 = 1 << 2;
/// Begins the tick supported or still.
const HELD: u16 = 1 << 3;
/// Much lighter than the other: it works out the push (see `light_body`).
const LIGHT: u16 = 1 << 4;

/// A relation, with what stays the same in every pass of the tick. Its
/// first body is the one whose list has the pair first.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pair {
    bodies: [u32; 2],
    flags: u16,
    /// Centre distance at which the two touch.
    reach: i64,
    /// The first body's stored start minus the second's.
    apart: Fixed3,
    /// Each body's share of a correction of places if neither is above the
    /// other, by the capped masses, and of momentum, by the true ones.
    placing: [i64; 2],
    momentum: [i64; 2],
    /// Relations assumed to push each body in the first pass.
    first_pushes: [i64; 2],
}

// What one pass found (`PairOut::flags`).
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

/// What one pass leaves of a relation for its two bodies. Normals point
/// from the second body to the first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PairOut {
    flags: u16,
    /// Moment up to which the bodies may travel in this pass (see `relax`).
    until: i64,
    /// Moves the starts out of an overlap: the normal and each body's part.
    start: Fixed3,
    start_far: [i64; 2],
    /// Moves the places where the bodies end the tick.
    end: Fixed3,
    end_far: [i64; 2],
    /// The push on each body's momentum, with friction in the last pass.
    off: [Fixed3; 2],
}

/// Friction on the two bodies' places, in the last pass.
pub(crate) type Rubs = [Fixed3; 2];

/// What a relation leaves one of its bodies.
#[derive(Clone, Copy)]
pub(crate) struct Share<'a> {
    out: &'a PairOut,
    rubs: &'a Rubs,
    side: usize,
}

impl Share<'_> {
    #[inline]
    fn has(&self, flag: u16) -> bool {
        self.out.flags >> (SIDE + 4 * self.side as u32) & flag != 0
    }

    #[inline]
    fn found(&self, flag: u16) -> bool {
        self.out.flags & flag != 0
    }

    #[inline]
    fn toward(&self, normal: Fixed3) -> Fixed3 {
        if self.side == 0 { normal } else { normal.map(|c| -c) }
    }

    #[inline]
    pub fn takes_part(&self) -> bool {
        self.has(TAKES_PART)
    }

    /// Whether this body, and the other, cannot be pushed in this pass.
    #[inline]
    pub fn fixed(&self) -> [bool; 2] {
        [self.has(FIXED), self.out.flags >> (SIDE + 4 * (1 - self.side as u32)) & FIXED != 0]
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
    pub wake_speed: i64,
    pub margin: i64,
    pub first: bool,
    pub last: bool,
}

/// Every relation of the tick once, and where each body's list finds it.
#[derive(Default)]
pub(crate) struct PairTable {
    pairs: Vec<Pair>,
    /// By entry of `Relations`: the pair, with [`SECOND`].
    refs: Vec<u32>,
}

impl PairTable {
    pub fn new(scene: Scene) -> Self {
        let Scene { bodies, relations, .. } = scene;
        let count = bodies.len();
        // An entry owns its pair if the other body's entry comes later.
        let owns = |entry: usize| entry < relations.mirror(entry);
        let entries = |i: usize| relations.first(i)..relations.first(i) + relations.of(i).len();
        let mut first: Vec<u32> = Vec::with_capacity(count + 1);
        first.push(0);
        first.par_extend((0..count).into_par_iter().map(|i| entries(i).filter(|&e| owns(e)).count() as u32));
        for i in 0..count {
            first[i + 1] += first[i];
        }
        let first = &first;
        let own: Vec<u32> = (0..count)
            .into_par_iter()
            .flat_map_iter(|i| {
                let mut next = first[i];
                entries(i).map(move |e| {
                    let pair = next;
                    next += u32::from(owns(e));
                    if owns(e) { pair } else { u32::MAX }
                })
            })
            .collect();
        let refs = (0..own.len()).into_par_iter().map(|e| if owns(e) { own[e] } else { own[relations.mirror(e)] | SECOND }).collect();
        let pairs = (0..count)
            .into_par_iter()
            .flat_map_iter(|i| {
                let others = relations.of(i);
                entries(i).zip(others).filter(move |&(e, _)| owns(e)).map(move |(_, &j)| Pair::new(i as u32, j, bodies))
            })
            .collect();
        Self { pairs, refs }
    }

    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    /// Visit every pair: `outs` and, in the last pass, `rubs` by pair.
    pub fn visit_all(&self, states: &[PassState], cx: &PassContext, outs: &mut [PairOut], rubs: &mut [Rubs]) {
        let visit = |(task, (outs, rubs)): (usize, (&mut [PairOut], &mut [Rubs]))| {
            let pairs = &self.pairs[task * TASK..];
            for ((pair, out), rub) in pairs.iter().zip(outs).zip(rubs) {
                let [a, b] = pair.bodies.map(|i| &states[i as usize]);
                let (found, rubbed) = pair.visit(a, b, cx);
                *out = found;
                if cx.last {
                    *rub = rubbed;
                }
            }
        };
        outs.par_chunks_mut(TASK).zip(rubs.par_chunks_mut(TASK)).enumerate().for_each(visit);
    }

    /// What the relation of `entry` leaves the body that lists it there.
    #[inline]
    pub fn share<'a>(&self, entry: usize, outs: &'a [PairOut], rubs: &'a [Rubs]) -> Share<'a> {
        let at = self.refs[entry];
        let pair = (at & !SECOND) as usize;
        Share { out: &outs[pair], rubs: &rubs[pair], side: (at >> 31) as usize }
    }
}

impl Pair {
    fn new(a: u32, b: u32, bodies: &[Body]) -> Self {
        let (first, second) = (&bodies[a as usize], &bodies[b as usize]);
        let flags = |body: &Body, other: &Body| {
            let still = body.is_still();
            u16::from(body.immovable) * IMMOVABLE
                | u16::from(body.asleep) * ASLEEP
                | u16::from(still) * STILL
                | u16::from(body.supported || still) * HELD
                | u16::from(is_light_for(body, other)) * LIGHT
        };
        // The same quotients `PairState::shares` took in every pass.
        let own = |weights: [i64; 2]| {
            let both = weights[0] + weights[1];
            weights.map(|weight| if both > 0 { ratio(weight, both) } else { 0 })
        };
        Self {
            bodies: [a, b],
            flags: flags(first, second) | flags(second, first) << 8,
            reach: reach(first, second),
            apart: offset(first.motion.pos, second.motion.pos),
            placing: own([capped(second.mass, first.mass), capped(first.mass, second.mass)]),
            momentum: own([second.mass, first.mass]),
            first_pushes: [first_pushes(first, second), first_pushes(second, first)],
        }
    }

    #[inline]
    fn has(&self, side: usize, flag: u16) -> bool {
        self.flags >> (8 * side as u32) & flag != 0
    }

    /// The pass's result for both bodies, from their states before it. What
    /// each body does with it is in `solver::relax`.
    #[inline]
    pub fn visit(&self, a: &PassState, b: &PassState, cx: &PassContext) -> (PairOut, Rubs) {
        let mut out = PairOut { until: UNIT, ..PairOut::default() };
        let mut rubs = Rubs::default();
        let sleeps = [self.has(0, ASLEEP) && !a.struck, self.has(1, ASLEEP) && !b.struck];
        // An immovable body takes nothing; a sleeper nothing from what is
        // still itself.
        let mut takes_part = [0, 1].map(|s| !self.has(s, IMMOVABLE) && !(sleeps[s] && (sleeps[1 - s] || self.has(1 - s, STILL))));
        if !(takes_part[0] || takes_part[1]) {
            return (out, rubs);
        }
        let start = sub(add(self.apart, a.shift), b.shift);
        let off = sub(a.off, b.off);
        let mut fixed = [0, 1].map(|s| self.has(s, IMMOVABLE) || sleeps[s]);
        // A sleeping body does not yield to what merely leans on it, but a
        // hit moves it at once: otherwise a pebble would stop a truck.
        if sleeps[0] || sleeps[1] {
            let strikes = self.strikes(start, off, cx);
            for s in 0..2 {
                if sleeps[s] {
                    takes_part[s] &= strikes;
                    fixed[s] = !strikes;
                }
            }
            if !(takes_part[0] || takes_part[1]) {
                return (out, rubs);
            }
        }
        let works_out = [0, 1].map(|s| self.has(s, LIGHT));
        let takes_press = [0, 1].map(|s| !works_out[s] && self.has(1 - s, LIGHT) && !fixed[1 - s]);
        for s in 0..2 {
            let side = u16::from(takes_part[s]) * TAKES_PART
                | u16::from(fixed[s]) * FIXED
                | u16::from(works_out[s]) * WORKS_OUT
                | u16::from(takes_press[s]) * TAKES_PRESS;
            out.flags |= side << (SIDE + 4 * s as u32);
        }
        let model = cx.model;
        let sides = Sides { fixed, held: [a.held || self.has(0, HELD), b.held || self.has(1, HELD)], stopped: [a.stopped, b.stopped] };
        let pushes = |counted: [u32; 2]| {
            [0, 1].map(|s| if cx.first { self.first_pushes[s] } else { i64::from(counted[s].max(1)) * PUSH })
        };
        // Overlapping at the start they touch at once, along the line of
        // their centres, whatever the motion. A pair overlapping at the
        // start may not get closer; removing that overlap is the job of the
        // start wishes.
        let overlap = self.reach * self.reach - dot(start, start);
        let (target, at_start) = if overlap >= 0 {
            let (length, normal) = length_and_unit(start).unwrap_or_else(|| (0, self.fallback(cx)));
            (length, Some(normal))
        } else {
            (self.reach, None)
        };
        if overlap > 0 {
            let normal = at_start.unwrap_or_default();
            let mine = sides.shares(self.placing, height(model, normal));
            out.flags |= START;
            out.start = normal;
            out.start_far = mine.map(|mine| part(self.reach - target, mine));
        }
        // Where the two bodies end up, and what momentum they keep, are
        // solved side by side from the same relation (see `PairState`).
        let end = sub(sub(a.end, a.shift), sub(b.end, b.shift));
        let end_touch = self.touch(start, end, at_start, cx);
        if let Some((time, normal)) = end_touch {
            let mine = sides.shares(self.placing, sides.resting_height(end, normal, model));
            let error = target - along(add(start, end), normal);
            out.flags |= END_TOUCH;
            // A correction across the free path can run out of room in
            // the envelope. Shorten travel along the path until the normal
            // error fits well inside the margin. Later passes can then
            // finish the correction. Reserve the final pass for friction.
            if !cx.last && error > cx.margin {
                let remaining = ratio(cx.margin, 2 * error);
                out.until = time + part(UNIT - time, remaining);
            }
            if error > 0 {
                out.flags |= END_PUSH;
                out.end = normal;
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
            return (out, rubs);
        }
        // The same motion touches at the same moment and place.
        let off_touch = if at_start.is_none() && off == end { end_touch } else { self.touch(start, off, at_start, cx) };
        if let Some((_, normal)) = off_touch {
            let mine = sides.shares(self.momentum, sides.resting_height(off, normal, model));
            let split = split(mine, pushes([a.off_pushes, b.off_pushes]));
            let error = target - along(add(start, off), normal);
            out.flags |= OFF_TOUCH | u16::from(error > 0) * OFF_PUSH;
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
        (out, rubs)
    }

    /// When and along which normal the two touch while the first moves by
    /// `motion` more than the second.
    #[inline(always)]
    fn touch(&self, start: Fixed3, motion: Fixed3, at_start: Option<Fixed3>, cx: &PassContext) -> Option<(i64, Fixed3)> {
        if let Some(normal) = at_start {
            return Some((0, normal));
        }
        let (time, at) = first_touch(start, motion, self.reach)?;
        Some((time, self.unit(at, cx)))
    }

    /// The two meet during the tick with a closing normal speed above the
    /// waking speed. In particular, an overlapping pair can touch at time
    /// zero while sliding past or separating from each other.
    #[inline]
    fn strikes(&self, start: Fixed3, off: Fixed3, cx: &PassContext) -> bool {
        let speed = cx.wake_speed.abs();
        dot(off, off) > speed * speed
            && first_touch(start, off, self.reach).is_some_and(|(_, at)| along(off, self.unit(at, cx)) < -speed)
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

/// What a pass needs to know of the two bodies besides their motion.
struct Sides {
    fixed: [bool; 2],
    /// Something kept the body from falling in the previous pass.
    held: [bool; 2],
    /// The body's place is held up more than its momentum.
    stopped: [bool; 2],
}

impl Sides {
    /// Height of the first body above the second (see `shares`) if one of
    /// them rests on the other, else 0.
    #[inline]
    fn resting_height(&self, motion: Fixed3, normal: Fixed3, model: &ContactModel) -> i64 {
        let up = height(model, normal);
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
