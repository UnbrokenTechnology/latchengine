//! What one relation does to one of its two bodies in one pass.

use super::fixed::{to_fixed, Fixed3};
use crate::collision::fallback_normal::fallback_normal;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{add, dot, scale, sub};

/// One of two related bodies as the previous pass left it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    pub key: u64,
    pub mass: f32,
    /// Cannot be pushed in this pass: asleep or immovable.
    pub fixed: bool,
    /// Something kept the body from falling in the previous pass: it can
    /// carry what rests on it.
    pub held: bool,
    /// The body's place is held up more than its momentum: it presses on
    /// something that does not give way.
    pub stopped: bool,
    /// Relations pushing the body's start, its end and its momentum.
    pub start_pushes: f32,
    pub end_pushes: f32,
    pub off_pushes: f32,
}

/// Two related bodies as the previous pass left them, seen from one side.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PairState {
    pub me: Side,
    pub other: Side,
    /// Centre distance at which the two touch.
    pub reach: f32,
    /// This body's (shifted) start minus the other's.
    pub start: [f32; 3],
    /// How this body's place moves over the tick, minus the other's.
    pub end: [f32; 3],
    /// This body's momentum, as a displacement, minus the other's.
    pub off: [f32; 3],
}

/// The relation's push on this body. The other body, computing the same
/// relation from its side, gets the complementary share, so the two changes
/// of momentum are equal and opposite (except where the ground takes it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PairPush {
    /// Moves the start out of an overlap.
    pub start: Fixed3,
    /// Moves the place where the body ends the tick.
    pub end: Fixed3,
    /// Changes the momentum it ends the tick with.
    pub off: Fixed3,
    pub pushes_start: bool,
    pub pushes_end: bool,
    pub pushes_off: bool,
    /// The two bodies touch at some moment of the tick.
    pub touches: bool,
}

/// Places may be shared out as if no body weighed more than this many times
/// another. With the true ratio, two trucks would need thousands of passes to
/// find out that the pebble between them cannot get away. Momentum always
/// goes by the true masses.
const MOST_UNEQUAL: f32 = 2.0;

/// The correction of one of the three: the push on this body, whether there
/// was any, and whether the two touch.
type Correction = (Fixed3, bool, bool);

impl PairState {
    /// Solve the relation. `last`: the final pass, which adds friction.
    ///
    /// Where bodies end up and what momentum they keep are solved side by
    /// side from the same relation. In calm scenes both give the same. They
    /// differ where a body cannot follow its momentum within the tick: it
    /// stays near the path its relations were searched for, or is stuck.
    ///
    /// A body pushed by `n` relations at once would overshoot if each acted
    /// alone, so each relation corrects `1 / (w·n + w'·n')` of its error,
    /// `w` and `w'` being the two bodies' shares (mass splitting, Tonge et
    /// al. 2012). Both sides use the same number, so a push and its
    /// counter-push stay equal.
    #[inline]
    pub fn solve(&self, model: &ContactModel, last: bool) -> PairPush {
        let mut out = PairPush::default();
        let places = [capped(self.other.mass, self.me.mass), capped(self.me.mass, self.other.mass)];
        let masses = [self.other.mass, self.me.mass];
        let dist_sq = dot(self.start, self.start);
        if dist_sq < self.reach * self.reach {
            let n = self.unit(self.start);
            let (mine, split) = self.shares(places, height(model, n), (self.me.start_pushes, self.other.start_pushes));
            out.start = to_fixed(scale(n, (self.reach - dist_sq.sqrt()) * mine / split));
            out.pushes_start = true;
        }
        let pushes = (self.me.end_pushes, self.other.end_pushes);
        let (end, pushes_end, touches_end) = self.respond(self.end, places, pushes, model, last);
        let pushes = (self.me.off_pushes, self.other.off_pushes);
        let (off, pushes_off, touches_off) = self.respond(self.off, masses, pushes, model, last);
        PairPush { end, off, pushes_end, pushes_off, touches: touches_end || touches_off, ..out }
    }

    /// Keep the two from meeting while they move by `motion` (this body's
    /// minus the other's): no closer along the contact normal than touching.
    #[inline]
    fn respond(&self, motion: [f32; 3], weights: [f32; 2], pushes: (f32, f32), model: &ContactModel, last: bool) -> Correction {
        let Some((_, at)) = first_touch(self.start, motion, self.reach) else {
            return Correction::default();
        };
        let n = self.unit(at);
        let up = height(model, n);
        let (below, above) = if up > 0.0 { (&self.other, &self.me) } else { (&self.me, &self.other) };
        let resting = below.held && (above.stopped || dot(motion, motion) <= model.resting_sq);
        let (mine, split) = self.shares(weights, if resting { up } else { 0.0 }, pushes);
        // A pair overlapping at the start may not get closer; removing that
        // overlap is the start push's job.
        let target = self.reach.min(dot(self.start, self.start).sqrt());
        let error = target - dot(add(self.start, motion), n);
        let mut push = if error > 0.0 { scale(n, error * mine / split) } else { [0.0; 3] };
        if last {
            let tangent = sub(motion, scale(n, dot(motion, n)));
            push = sub(push, scale(tangent, mine * model.friction.min(1.0 / split)));
        }
        (to_fixed(push), error > 0.0, true)
    }

    /// The two meet during the tick, faster than `speed`.
    #[inline]
    pub fn strikes(&self, speed: f32) -> bool {
        dot(self.off, self.off) > speed * speed && first_touch(self.start, self.off, self.reach).is_some()
    }

    /// This body's share of the correction, and the number of relations the
    /// correction is split over. `weights`: the shares of the two bodies, up
    /// to a common factor, if neither is above the other; the lighter one
    /// moves more. `height` (-1 to 1) shifts the correction to the upper of
    /// two bodies resting on each other, whatever they weigh: 1 or -1 leaves
    /// all of it to the upper one.
    #[inline]
    fn shares(&self, weights: [f32; 2], height: f32, pushes: (f32, f32)) -> (f32, f32) {
        let both = weights[0] + weights[1];
        let share = |weight: f32, height: f32| {
            let part = weight / both;
            if height < 0.0 { part * (1.0 + height) } else { part + (1.0 - part) * height }
        };
        let (mine, other) = match (self.me.fixed, self.other.fixed) {
            (true, _) => (0.0, 1.0),
            (false, true) => (1.0, 0.0),
            (false, false) => (share(weights[0], height), share(weights[1], -height)),
        };
        (mine, mine * pushes.0 + other * pushes.1)
    }

    #[inline]
    fn unit(&self, v: [f32; 3]) -> [f32; 3] {
        let len = dot(v, v).sqrt();
        if len > 1e-3 { scale(v, 1.0 / len) } else { fallback_normal(self.me.key, self.other.key) }
    }
}

/// `mass`, but at most `MOST_UNEQUAL` times the other.
#[inline]
fn capped(mass: f32, other: f32) -> f32 {
    mass.min(other * MOST_UNEQUAL)
}

/// How much this body is above the other along the normal `n`: 1 from 60°
/// above the horizontal, -1 from 60° below.
#[inline]
fn height(model: &ContactModel, n: [f32; 3]) -> f32 {
    (2.0 * dot(n, model.up)).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both sides of a relation, whatever its state, compute pushes that
    /// add up: the two changes of momentum are opposite, and together the
    /// two bodies correct what one of them alone would have to. So any
    /// server may solve it.
    #[test]
    fn both_sides_agree() {
        let model = ContactModel { reach: 0.0, friction: 0.2, up: [0.0; 3], resting_sq: 40_000.0 };
        let mut h = 1u64;
        let mut next = |span: f32| {
            h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) ^ 0x1234_5678;
            ((h >> 40) as f32 / 16_777_216.0 - 0.5) * span
        };
        let masses = [1.0, 1.0, 10.0, 100.0, 1_000.0];
        let mut pushed = 0;
        for case in 0..10_000usize {
            let start = if case % 100 == 0 { [0.0; 3] } else { [next(3_000.0), next(3_000.0), next(3_000.0)] };
            let side = |key, n: usize, held| Side {
                key,
                mass: masses[n % 5],
                fixed: false,
                held,
                stopped: false,
                start_pushes: 1.0 + (n % 5) as f32,
                end_pushes: 1.0 + (n % 3) as f32,
                off_pushes: 1.0 + (n % 4) as f32,
            };
            let me = PairState {
                me: side(7, case, case % 2 == 0),
                other: side(1 << 40, case / 5, case % 3 == 0),
                reach: 2_000.0,
                start,
                end: [next(4_000.0), next(4_000.0), next(4_000.0)],
                off: [next(4_000.0), next(4_000.0), next(4_000.0)],
            };
            let other = PairState {
                me: me.other,
                other: me.me,
                start: me.start.map(|v| -v),
                end: me.end.map(|v| -v),
                off: me.off.map(|v| -v),
                ..me
            };
            let (a, b) = (me.solve(&model, case % 2 == 0), other.solve(&model, case % 2 == 0));
            assert_eq!((a.pushes_start, a.pushes_end, a.pushes_off, a.touches), (b.pushes_start, b.pushes_end, b.pushes_off, b.touches));
            for k in 0..3 {
                // Each push is rounded to 1/256 unit (half of it at most).
                let (p, q) = (a.off[k] as f64 * f64::from(me.me.mass), b.off[k] as f64 * f64::from(me.other.mass));
                let rounding = 0.6 * f64::from(me.me.mass + me.other.mass);
                assert!((p + q).abs() <= rounding + 1e-5 * p.abs(), "case {case}: {p} and {q}");
            }
            if me.me.mass == me.other.mass {
                assert_eq!(a.end, b.end.map(|v| -v), "case {case}");
                assert_eq!(a.start, b.start.map(|v| -v), "case {case}");
            }
            pushed += usize::from(a.pushes_off);
        }
        assert!(pushed > 1_000, "only {pushed} cases pushed");
    }
}
