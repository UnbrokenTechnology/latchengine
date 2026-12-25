//! What one relation does to one of its two bodies in one pass.
//!
//! The passes visit each pair once for both bodies (`pair_pass`). The
//! one-sided arithmetic here is what a light body works with
//! (`light_body`), and, in tests, what the one visit is compared with.

use super::body::Body;
use super::fixed::{to_fixed, Fixed3};
use super::memory::filled;
use crate::collision::fallback_normal::fallback_normal;
use crate::collision::sphere_kernel::ContactModel;
#[cfg(test)]
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, scale};
#[cfg(test)]
use crate::collision::vec3::{add, sub};

/// How many relations are assumed to push a body in the first pass, when
/// none has been counted yet, if its neighbors are as big as itself. 2 is
/// exact for a queue and settles piles.
const FIRST_GUESS: f32 = 2.0;

/// Relations assumed to push `body` in the first pass, seen from its
/// relation with `other`.
pub(super) fn first_pushes(body: &Body, other: &Body) -> f32 {
    // How many neighbors of the other's size fit around this body.
    let around = (body.diameter as f32 + other.diameter as f32) / (2.0 * other.diameter as f32);
    (FIRST_GUESS * around * around).max(FIRST_GUESS)
}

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
    /// Relations pushing the body's end and its momentum.
    /// (The first is read only by the one-sided arithmetic of the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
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
    /// (Read only by the one-sided arithmetic of the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub end: [f32; 3],
    /// This body's momentum, as a displacement, minus the other's.
    /// (Read only by the one-sided arithmetic of the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub off: [f32; 3],
}

/// Where one relation wants this body's place: `far` units along `normal`,
/// its share of what is missing. Several such wishes are combined by
/// [`together`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wish {
    pub normal: [f32; 3],
    pub far: f32,
}

#[cfg(test)]
/// What a relation asks of this body's place.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PlaceWishes {
    /// First contact time and remaining penetration along the normal.
    pub contact: Option<(f32, f32)>,
    /// Moves the start out of an overlap.
    pub start: Option<Wish>,
    /// Moves the place where the body ends the tick.
    pub end: Option<Wish>,
    /// Friction on that place, in the final pass.
    pub rub: Fixed3,
    /// The two bodies touch at some moment of the tick.
    pub touches: bool,
}

#[cfg(test)]
/// The relation's push on this body's momentum, as a displacement. The other
/// body, computing the same relation from its side, gets the complementary
/// share, so the two changes of momentum are equal and opposite (except
/// where the ground takes it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MomentumPush {
    pub off: Fixed3,
    pub pushes: bool,
    pub touches: bool,
}

/// How far all `wishes` together move a body. Wishes in the same direction
/// must not add up (a grain resting on three others would be lifted three
/// times too far), and those across or against each other have nothing to
/// share. So each is divided by how many point its way, itself included.
/// For a grain in the hollow of three others that is exact. `many` is only
/// memory.
pub(crate) fn together(wishes: &[Wish], many: &mut Vec<i64>) -> Fixed3 {
    // For each wish, how many point its way. Two wishes point each other's
    // way by the same amount, so it is worked out once for both. Added up as
    // integers: the order must not matter.
    let mut few = [0i64; 16];
    let same_way: &mut [i64] = if wishes.len() <= few.len() {
        &mut few[..wishes.len()]
    } else {
        filled(many, wishes.len(), 0)
    };
    let agree = |a: &Wish, b: &Wish| (dot(a.normal, b.normal).max(0.0) * 65_536.0).round() as i64;
    for (i, wish) in wishes.iter().enumerate() {
        same_way[i] += agree(wish, wish);
        for (j, other) in wishes[..i].iter().enumerate() {
            let both = agree(wish, other);
            same_way[i] += both;
            same_way[j] += both;
        }
    }
    let mut sum = Fixed3::default();
    for (wish, &same_way) in wishes.iter().zip(same_way.iter()) {
        let by = to_fixed(scale(wish.normal, wish.far / (same_way as f32 / 65_536.0).max(1.0)));
        sum = [sum[0] + by[0], sum[1] + by[1], sum[2] + by[2]];
    }
    sum
}

/// [`together`] the plain way: every wish against every other.
#[cfg(test)]
fn together_plainly(wishes: &[Wish]) -> Fixed3 {
    let mut sum = Fixed3::default();
    for wish in wishes {
        // Added up as integers: the order must not matter.
        let same_way: i64 = wishes.iter().map(|w| (dot(wish.normal, w.normal).max(0.0) * 65_536.0).round() as i64).sum();
        let by = to_fixed(scale(wish.normal, wish.far / (same_way as f32 / 65_536.0).max(1.0)));
        sum = [sum[0] + by[0], sum[1] + by[1], sum[2] + by[2]];
    }
    sum
}

/// Places may be shared out as if no body weighed more than this many times
/// another. With the true ratio, two trucks would need thousands of passes to
/// find out that the pebble between them cannot get away. Momentum always
/// goes by the true masses (and has `light_body` for the pebble).
const MOST_UNEQUAL: f32 = 2.0;

/// Fraction of a swept contact's missing distance corrected in one pass.
/// Lowering this also weakens the correction during impacts.
pub(super) const END_STEP: f32 = 0.6;

#[cfg(test)]
/// How two bodies touch that move by a given motion.
struct Touch {
    time: f32,
    normal: [f32; 3],
    /// How much closer than touching they would end along the normal.
    error: f32,
    /// This body's share of a correction, and the number of relations to
    /// split it over.
    mine: f32,
    split: f32,
}

#[cfg(test)]
impl PairState {
    /// Where the two bodies end up, and what momentum they keep
    /// (`momentum`), are solved side by side from the same relation. In calm
    /// scenes both give the same. They differ where a body cannot follow its
    /// momentum within the tick: it stays near the path its relations were
    /// searched for, or is stuck. `last`: the final pass, which adds friction.
    ///
    /// Every body makes up its own share of what is missing, whatever else
    /// pushes the other one. (When both waited for the one with the most
    /// neighbours, a small sphere could not get out from under a big one.)
    #[inline]
    pub fn places(&self, model: &ContactModel, last: bool) -> PlaceWishes {
        let mut out = PlaceWishes::default();
        let weights = [capped(self.other.mass, self.me.mass), capped(self.me.mass, self.other.mass)];
        let dist_sq = dot(self.start, self.start);
        if dist_sq < self.reach * self.reach {
            let normal = self.unit(self.start);
            let (mine, _) = self.shares(weights, height(model, normal), (1.0, 1.0));
            out.start = Some(Wish { normal, far: (self.reach - dist_sq.sqrt()) * mine });
        }
        if let Some(touch) = self.touch(self.end, weights, (self.me.end_pushes, self.other.end_pushes), model) {
            out.touches = true;
            out.contact = Some((touch.time, touch.error));
            if touch.error > 0.0 {
                out.end = Some(Wish { normal: touch.normal, far: touch.error * touch.mine * END_STEP });
            }
            if last {
                out.rub = to_fixed(touch.rub(self.end, model));
            }
        }
        out
    }

    /// The push on this body's momentum.
    ///
    /// A body pushed by `n` relations at once would overshoot if each acted
    /// alone, so each relation corrects `1 / (w·n + w'·n')` of its error,
    /// `w` and `w'` being the two bodies' shares (mass splitting, Tonge et
    /// al. 2012). Both sides use the same number, so a push and its
    /// counter-push stay equal.
    #[inline]
    pub fn momentum(&self, model: &ContactModel, last: bool) -> MomentumPush {
        let Some(touch) = self.touch_by_momentum(model) else { return MomentumPush::default() };
        let mut push = if touch.error > 0.0 { scale(touch.normal, touch.error * touch.mine / touch.split) } else { [0.0; 3] };
        if last {
            push = add(push, touch.rub(self.off, model));
        }
        MomentumPush { off: to_fixed(push), pushes: touch.error > 0.0, touches: true }
    }

    /// Only the friction of `momentum`, for a relation whose push was worked
    /// out by the lighter body (see `light_body`).
    #[inline]
    pub fn momentum_rub(&self, model: &ContactModel) -> Fixed3 {
        self.touch_by_momentum(model).map_or_else(Fixed3::default, |touch| to_fixed(touch.rub(self.off, model)))
    }

    fn touch_by_momentum(&self, model: &ContactModel) -> Option<Touch> {
        self.touch(self.off, [self.other.mass, self.me.mass], (self.me.off_pushes, self.other.off_pushes), model)
    }

    /// The contact of the two while they move by `motion` (this body's minus
    /// the other's): they may come no closer along its normal than touching.
    // Called for both placement and momentum in every pass. Keeping
    // the contact here lets each caller use only the fields it needs.
    #[inline(always)]
    fn touch(&self, motion: [f32; 3], weights: [f32; 2], pushes: (f32, f32), model: &ContactModel) -> Option<Touch> {
        let (time, at) = first_touch(self.start, motion, self.reach)?;
        let normal = self.unit(at);
        let (mine, split) = self.shares(weights, self.resting_height(motion, normal, model), pushes);
        let error = self.target() - dot(add(self.start, motion), normal);
        Some(Touch { time, normal, error, mine, split })
    }
}

impl PairState {
    /// A pair overlapping at the start may not get closer; removing that
    /// overlap is the job of `PlaceWishes::start`.
    #[inline]
    pub fn target(&self) -> f32 {
        self.reach.min(dot(self.start, self.start).sqrt())
    }

    /// Height of this body above the other (see `shares`) if one of them
    /// rests on the other, else 0.
    #[inline]
    pub fn resting_height(&self, motion: [f32; 3], normal: [f32; 3], model: &ContactModel) -> f32 {
        let up = height(model, normal);
        let (below, above) = if up > 0.0 { (&self.other, &self.me) } else { (&self.me, &self.other) };
        let resting = below.held && (above.stopped || dot(motion, motion) <= model.resting_sq);
        if resting { up } else { 0.0 }
    }

    /// The two meet during the tick with a closing normal speed above
    /// `speed`. In particular, an overlapping pair can touch at time zero
    /// while sliding past or separating from each other.
    #[cfg(test)]
    #[inline]
    pub fn strikes(&self, speed: f32) -> bool {
        let speed = speed.abs();
        dot(self.off, self.off) > speed * speed
            && first_touch(self.start, self.off, self.reach)
                .is_some_and(|(_, at)| dot(self.off, self.unit(at)) < -speed)
    }

    /// This body's share of the correction, and the number of relations the
    /// correction is split over. `weights`: the shares of the two bodies, up
    /// to a common factor, if neither is above the other; the lighter one
    /// moves more. `height` (-1 to 1) shifts the correction to the upper of
    /// two bodies resting on each other, whatever they weigh: 1 or -1 leaves
    /// all of it to the upper one.
    #[inline]
    pub fn shares(&self, weights: [f32; 2], height: f32, pushes: (f32, f32)) -> (f32, f32) {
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
    pub fn unit(&self, v: [f32; 3]) -> [f32; 3] {
        let len = dot(v, v).sqrt();
        if len > 1e-3 { scale(v, 1.0 / len) } else { fallback_normal(self.me.key, self.other.key) }
    }
}

#[cfg(test)]
impl Touch {
    /// What friction takes from a displacement `motion` along the contact.
    #[inline]
    fn rub(&self, motion: [f32; 3], model: &ContactModel) -> [f32; 3] {
        let tangent = sub(motion, scale(self.normal, dot(motion, self.normal)));
        scale(tangent, -self.mine * model.friction.min(1.0 / self.split))
    }
}

/// `mass`, but at most `MOST_UNEQUAL` times the other.
#[inline]
pub(super) fn capped(mass: f32, other: f32) -> f32 {
    mass.min(other * MOST_UNEQUAL)
}

/// How much this body is above the other along the normal `n`: 1 from 60°
/// above the horizontal, -1 from 60° below.
#[inline]
pub(super) fn height(model: &ContactModel, n: [f32; 3]) -> f32 {
    (2.0 * dot(n, model.up)).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fast_closing_motion_strikes() {
        let side = |key| Side {
            key,
            mass: 1.0,
            fixed: false,
            held: false,
            stopped: false,
            end_pushes: 1.0,
            off_pushes: 1.0,
        };
        let mut pair = PairState {
            me: side(1),
            other: side(2),
            reach: 2_000.0,
            start: [1_990.0, 0.0, 0.0],
            end: [0.0; 3],
            off: [0.0; 3],
        };
        for (motion, strikes) in [
            ([0.0, 150.0, 0.0], false),
            ([150.0, 0.0, 0.0], false),
            ([-40.0, 150.0, 0.0], false),
            ([-150.0, 0.0, 0.0], true),
        ] {
            pair.off = motion;
            assert_eq!(pair.strikes(80.0), strikes, "{motion:?}");
        }

        pair.start = [2_100.0, 0.0, 0.0];
        assert!(pair.strikes(80.0));
    }

    /// Both sides of a relation, whatever its state, compute pushes that
    /// add up: the two changes of momentum are opposite, and together the
    /// two bodies make up no more than what is missing between their places.
    /// So any server may solve it.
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
            let last = case % 2 == 0;
            let (a, b) = (me.momentum(&model, last), other.momentum(&model, last));
            assert_eq!((a.pushes, a.touches), (b.pushes, b.touches));
            for k in 0..3 {
                // Each push is rounded to 1/256 unit (half of it at most).
                let (p, q) = (a.off[k] as f64 * f64::from(me.me.mass), b.off[k] as f64 * f64::from(me.other.mass));
                let rounding = 0.6 * f64::from(me.me.mass + me.other.mass);
                assert!((p + q).abs() <= rounding + 1e-5 * p.abs(), "case {case}: {p} and {q}");
            }
            let (p, q) = (me.places(&model, last), other.places(&model, last));
            assert_eq!(p.touches, q.touches);
            let missing = [me.reach - dot(start, start).sqrt(), f32::MAX];
            for ((p, q), missing) in [(p.start, q.start), (p.end, q.end)].into_iter().zip(missing) {
                assert_eq!(p.is_some(), q.is_some());
                if let (Some(p), Some(q)) = (p, q) {
                    assert_eq!(p.normal, q.normal.map(|v| -v), "case {case}");
                    assert!(p.far >= 0.0 && q.far >= 0.0 && p.far + q.far <= missing * 1.0001, "case {case}");
                    if me.me.mass == me.other.mass {
                        assert_eq!(p.far, q.far, "case {case}");
                    }
                }
            }
            pushed += usize::from(a.pushes);
        }
        assert!(pushed > 1_000, "only {pushed} cases pushed");
    }

    /// In the hollow of three others each lifts as if it were alone; what
    /// pushes from two sides does not hold the two sides back; and the order
    /// makes no difference.
    #[test]
    fn wishes_in_one_direction_do_not_add_up() {
        let one = Wish { normal: [0.0, 1.0, 0.0], far: 100.0 };
        assert_eq!(together(&[one], &mut vec![5; 3]), [0, 25_600, 0]);
        assert_eq!(together(&[one, one, one], &mut vec![5; 3]).map(|v| (v + 2) / 4 * 4), [0, 25_600, 0]);
        let across = Wish { normal: [1.0, 0.0, 0.0], far: 10.0 };
        let against = Wish { normal: [0.0, -1.0, 0.0], far: 40.0 };
        assert_eq!(together(&[one, across, against], &mut vec![5; 3]), [2_560, 15_360, 0]);
        // Three contacts of a tetrahedron: normals 0.816 high.
        let (high, wide) = ((2.0f32 / 3.0).sqrt(), (1.0f32 / 3.0).sqrt());
        let hollow = [0.0f64, 2.0, 4.0].map(|turn| {
            let angle = turn * std::f64::consts::PI / 3.0;
            Wish { normal: [wide * angle.cos() as f32, high, wide * angle.sin() as f32], far: 100.0 * high }
        });
        let lifted = together(&hollow, &mut vec![5; 3]);
        assert!((lifted[1] - 25_600).abs() < 30 && lifted[0].abs() < 30 && lifted[2].abs() < 30, "{lifted:?}");
        assert_eq!(lifted, together(&[hollow[2], hollow[0], hollow[1]], &mut vec![5; 3]));
    }

    /// `together` gives the bits of the plain sum: few and many wishes,
    /// some the same.
    #[test]
    fn one_sum_per_pair_of_wishes() {
        let mut h = 5u64;
        let mut next = |span: f32| {
            h = h.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((h >> 40) as f32 / 16_777_216.0 - 0.5) * span
        };
        for case in 0..4_000 {
            let count = [0, 1, 1, 2, 3, 5, 8, 16, 17, 40][case % 10];
            let mut wishes: Vec<Wish> = (0..count)
                .map(|_| {
                    let v = [next(2.0), next(2.0), next(2.0)];
                    Wish { normal: scale(v, 1.0 / dot(v, v).sqrt().max(1e-3)), far: next(4_000.0) + 1_000.0 }
                })
                .collect();
            if case % 4 == 1 && count > 1 {
                wishes[0] = wishes[count - 1];
            }
            assert_eq!(together(&wishes, &mut vec![5; 3]), together_plainly(&wishes), "case {case}");
        }
    }
}
