//! What one relation does to one of its two bodies in one pass.
//!
//! The passes visit each pair once for both bodies (`pair_pass`). The
//! one-sided arithmetic here is what a light body works with
//! (`light_body`), and, in tests, what the one visit is compared with.

use crate::collision::fallback_normal::fallback_normal;
use super::body::Body;
use crate::collision::sphere_kernel::ContactModel;
#[cfg(test)]
use crate::collision::sweep_toi::first_touch;
use crate::fixed::{add, along, dot, length, round_div, round_shift, unit, Fixed3, UNIT, UNIT_BITS};
#[cfg(test)]
use crate::fixed::{along_by, part, ratio, scale, sub};

/// One relation that pushes a body. The first pass guesses at parts of one.
pub(crate) const PUSH: i64 = 1 << PUSH_BITS;
pub(crate) const PUSH_BITS: u32 = 8;

/// How many relations are assumed to push a body in the first pass, when
/// none has been counted yet, if its neighbours are as big as itself. 2 is
/// exact for a queue and settles piles.
const FIRST_GUESS: i64 = 2;

/// Above this many diameters the first guess grows no further.
const MOST_AROUND: i64 = 1 << 10;

/// Relations assumed to push `body` in the first pass, in [`PUSH`]es, seen
/// from its relation with `other`.
pub(crate) fn first_pushes(body: &Body, other: &Body) -> i64 {
    // How many neighbours of the other's size fit around this body.
    let (own, theirs) = (i64::from(body.diameter), i64::from(other.diameter));
    let around = ((own + theirs) * (PUSH / 2) / theirs).min(MOST_AROUND * PUSH);
    FIRST_GUESS * ((around * around) >> PUSH_BITS).max(PUSH)
}

/// One of two related bodies as the previous pass left it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    pub key: u64,
    pub mass: i64,
    /// The mass places are shared out by: `mass`, or with a record of an
    /// impact the mass of the bodies pushing this one as well (see `record`).
    /// (Read only by the one-sided arithmetic of the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub place: i64,
    /// Cannot be pushed in this pass: asleep or immovable.
    pub fixed: bool,
    /// Something kept the body from falling in the previous pass: it can
    /// carry what rests on it.
    pub held: bool,
    /// The body's place is held up more than its momentum: it presses on
    /// something that does not give way.
    pub stopped: bool,
    /// Relations pushing the body's end and its momentum, in [`PUSH`]es.
    /// (The first is read only by the one-sided arithmetic of the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub end_pushes: i64,
    pub off_pushes: i64,
}

/// Two related bodies as the previous pass left them, seen from one side.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PairState {
    pub me: Side,
    pub other: Side,
    /// Centre distance at which the two touch.
    pub reach: i64,
    /// This body's (shifted) start minus the other's.
    pub start: Fixed3,
    /// How this body's place moves over the tick, minus the other's. (This
    /// and the next are read only by the one-sided arithmetic of the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub end: Fixed3,
    /// This body's momentum, as a displacement, minus the other's.
    #[cfg_attr(not(test), allow(dead_code))]
    pub off: Fixed3,
    /// What an impact record adds to the other's momentum as this body sees
    /// it (`record::seen`): one of the two holds a push for the other. It
    /// can only make the push between them smaller (`touch_by_momentum`).
    pub held: Fixed3,
}

/// Where one relation wants this body's place: `far` along `normal`,
/// its share of what is missing. Several such wishes are combined by
/// [`together`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wish {
    pub normal: Fixed3,
    pub far: i64,
}

/// What a relation asks of this body's place.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PlaceWishes {
    /// First contact time and remaining penetration along the normal.
    pub contact: Option<(i64, i64)>,
    /// Moves the start out of an overlap.
    pub start: Option<Wish>,
    /// Moves the place where the body ends the tick.
    pub end: Option<Wish>,
    /// Friction on that place, in the final pass.
    pub rub: Fixed3,
    /// The two bodies touch at some moment of the tick.
    pub touches: bool,
}

/// The relation's push on this body's momentum, as a displacement. The other
/// body, computing the same relation from its side, gets the complementary
/// share, so the two changes of momentum are equal and opposite (except
/// where the ground takes it).
#[cfg(test)]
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
/// For a grain in the hollow of three others that is exact.
///
/// A wish that nothing shares is divided by `UNIT`, which is a rounding
/// shift: `round_div(v, 2^30)` and `round_shift(v, 30)` both round to the
/// nearest with halves away from zero (`one_sum_per_pair_of_wishes`).
pub(crate) fn together(wishes: &[Wish]) -> Fixed3 {
    // For each wish, how many point its way. Two wishes point each other's
    // way by the same amount (a dot product, rounded once), so it is worked
    // out once for both.
    let mut few = [0i64; 16];
    let mut many = Vec::new();
    let same_way: &mut [i64] = if wishes.len() <= few.len() {
        &mut few[..wishes.len()]
    } else {
        many.resize(wishes.len(), 0);
        &mut many
    };
    for (i, wish) in wishes.iter().enumerate() {
        same_way[i] += along(wish.normal, wish.normal).max(0);
        for (j, other) in wishes[..i].iter().enumerate() {
            let both = along(wish.normal, other.normal).max(0);
            same_way[i] += both;
            same_way[j] += both;
        }
    }
    let mut sum = Fixed3::default();
    for (wish, &same_way) in wishes.iter().zip(same_way.iter()) {
        let by = same_way.max(UNIT);
        sum = add(sum, wish.normal.map(|n| if by == UNIT { round_shift(n * wish.far, UNIT_BITS) } else { round_div(n * wish.far, by) }));
    }
    sum
}

/// [`together`] as it was first written: every wish against every other,
/// and a division for each coordinate.
#[cfg(test)]
fn together_plainly(wishes: &[Wish]) -> Fixed3 {
    let mut sum = Fixed3::default();
    for wish in wishes {
        let same_way: i64 = wishes.iter().map(|w| along(wish.normal, w.normal).max(0)).sum();
        sum = add(sum, wish.normal.map(|n| round_div(n * wish.far, same_way.max(UNIT))));
    }
    sum
}

/// Places may be shared out as if no body weighed more than this many times
/// another. With the true ratio, two trucks would need thousands of passes to
/// find out that the pebble between them cannot get away. Momentum always
/// goes by the true masses (and has `light_body` for the pebble).
const MOST_UNEQUAL: i64 = 2;

/// Fraction of a swept contact's missing distance corrected in one pass.
/// Lowering this also weakens the correction during impacts.
pub(super) const END_STEP: i64 = UNIT * 3 / 5;

/// Fractional bits of the number of relations a correction is split over.
pub(super) const SPLIT_BITS: u32 = 16;

/// How two bodies touch that move by a given motion.
#[cfg(test)]
struct Touch {
    time: i64,
    normal: Fixed3,
    /// How much closer than touching they would end along the normal.
    error: i64,
    /// This body's share of a correction, and the number of relations to
    /// split it over, in [`SPLIT_BITS`].
    mine: i64,
    split: i64,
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
        let weights = [capped(self.other.place, self.me.place), capped(self.me.place, self.other.place)];
        if dot(self.start, self.start) < self.reach * self.reach {
            let normal = self.unit(self.start);
            let (mine, _) = self.shares(weights, height(model, normal), (PUSH, PUSH));
            out.start = Some(Wish { normal, far: part(self.reach - length(self.start), mine) });
        }
        if let Some(touch) = self.touch(self.end, weights, (self.me.end_pushes, self.other.end_pushes), model) {
            out.touches = true;
            out.contact = Some((touch.time, touch.error));
            if touch.error > 0 {
                out.end = Some(Wish { normal: touch.normal, far: part(touch.error, part(touch.mine, END_STEP)) });
            }
            if last {
                out.rub = touch.rub(self.end, model);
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
        let mut push = if touch.error > 0 { along_by(touch.normal, touch.error, (touch.mine << SPLIT_BITS) / touch.split) } else { [0; 3] };
        if last {
            push = add(push, touch.rub(self.off, model));
        }
        MomentumPush { off: push, pushes: touch.error > 0, touches: true }
    }

    /// Only the friction of `momentum`, for a relation whose push was worked
    /// out by the lighter body (see `light_body`).
    #[inline]
    pub fn momentum_rub(&self, model: &ContactModel) -> Fixed3 {
        self.touch_by_momentum(model).map_or_else(Fixed3::default, |touch| touch.rub(self.off, model))
    }

    /// The contact by the true momentum of the two. A push that one holds
    /// for the other (`held`) counts as received already, as far as that
    /// leaves less to correct: the error is the smaller of the two, along
    /// the same normal. So a record never makes a push larger than it is
    /// without the record, never turns it round and never starts one, and
    /// both sides find the same (`held` and the normal change sign together).
    fn touch_by_momentum(&self, model: &ContactModel) -> Option<Touch> {
        let mut touch = self.touch(self.off, [self.other.mass, self.me.mass], (self.me.off_pushes, self.other.off_pushes), model)?;
        touch.error += along(self.held, touch.normal).min(0);
        Some(touch)
    }

    /// The contact of the two while they move by `motion` (this body's minus
    /// the other's): they may come no closer along its normal than touching.
    // Called for both placement and momentum in every pass. Keeping
    // the contact here lets each caller use only the fields it needs.
    #[inline(always)]
    fn touch(&self, motion: Fixed3, weights: [i64; 2], pushes: (i64, i64), model: &ContactModel) -> Option<Touch> {
        let (time, at) = first_touch(self.start, motion, self.reach)?;
        let normal = self.unit(at);
        let (mine, split) = self.shares(weights, self.resting_height(motion, normal, model), pushes);
        let error = self.target() - along(add(self.start, motion), normal);
        Some(Touch { time, normal, error, mine, split })
    }

    /// The two meet during the tick with a closing normal speed above
    /// `speed`. In particular, an overlapping pair can touch at time zero
    /// while sliding past or separating from each other.
    #[inline]
    pub fn strikes(&self, speed: i64) -> bool {
        let speed = speed.abs();
        dot(self.off, self.off) > speed * speed
            && first_touch(self.start, self.off, self.reach)
                .is_some_and(|(_, at)| along(self.off, self.unit(at)) < -speed)
    }

    /// This body's share of the correction, and the number of relations the
    /// correction is split over. `weights`: the shares of the two bodies, up
    /// to a common factor, if neither is above the other; the lighter one
    /// moves more. `height` (-1 to 1, in 2^30ths) shifts the correction to the upper of
    /// two bodies resting on each other, whatever they weigh: 1 or -1 leaves
    /// all of it to the upper one.
    #[inline]
    pub fn shares(&self, weights: [i64; 2], height: i64, pushes: (i64, i64)) -> (i64, i64) {
        let both = weights[0] + weights[1];
        let share = |weight: i64, height: i64| {
            let own = ratio(weight, both);
            if height < 0 { part(own, UNIT + height) } else { own + part(UNIT - own, height) }
        };
        let (mine, other) = match (self.me.fixed, self.other.fixed) {
            (true, _) => (0, UNIT),
            (false, true) => (UNIT, 0),
            (false, false) => (share(weights[0], height), share(weights[1], -height)),
        };
        (mine, (mine * pushes.0 + other * pushes.1) >> (UNIT_BITS + PUSH_BITS - SPLIT_BITS))
    }
}

impl PairState {
    /// A pair overlapping at the start may not get closer; removing that
    /// overlap is the job of `PlaceWishes::start`.
    #[inline]
    pub fn target(&self) -> i64 {
        self.reach.min(length(self.start))
    }

    /// Height of this body above the other (see `shares`) if one of them
    /// rests on the other, else 0.
    #[inline]
    pub fn resting_height(&self, motion: Fixed3, normal: Fixed3, model: &ContactModel) -> i64 {
        let up = height(model, normal);
        let (below, above) = if up > 0 { (&self.other, &self.me) } else { (&self.me, &self.other) };
        let resting = below.held && (above.stopped || dot(motion, motion) <= model.resting_sq);
        if resting { up } else { 0 }
    }

    #[inline]
    pub fn unit(&self, v: Fixed3) -> Fixed3 {
        unit(v).unwrap_or_else(|| fallback_normal(self.me.key, self.other.key))
    }
}

#[cfg(test)]
impl Touch {
    /// What friction takes from a displacement `motion` along the contact.
    #[inline]
    fn rub(&self, motion: Fixed3, model: &ContactModel) -> Fixed3 {
        let tangent = sub(motion, scale(self.normal, along(motion, self.normal)));
        let most = (UNIT << SPLIT_BITS) / self.split;
        scale(tangent, -part(self.mine, model.friction.min(most)))
    }
}

/// `mass`, but at most `MOST_UNEQUAL` times the other.
#[inline]
pub(super) fn capped(mass: i64, other: i64) -> i64 {
    mass.min(other * MOST_UNEQUAL)
}

/// How much this body is above the other along the normal `n`: 1 from 60°
/// above the horizontal, -1 from 60° below.
#[inline]
pub(super) fn height(model: &ContactModel, n: Fixed3) -> i64 {
    (2 * along(n, model.up)).clamp(-UNIT, UNIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::ONE;

    #[test]
    fn only_fast_closing_motion_strikes() {
        let side = |key| Side {
            key,
            mass: 1,
            place: 1,
            fixed: false,
            held: false,
            stopped: false,
            end_pushes: PUSH,
            off_pushes: PUSH,
        };
        let mut pair = PairState {
            me: side(1),
            other: side(2),
            reach: 2_000 * ONE,
            start: [1_990 * ONE, 0, 0],
            end: [0; 3],
            off: [0; 3],
            held: [0; 3],
        };
        for (motion, strikes) in [
            ([0, 150, 0], false),
            ([150, 0, 0], false),
            ([-40, 150, 0], false),
            ([-150, 0, 0], true),
        ] {
            pair.off = motion.map(|c| c * ONE);
            assert_eq!(pair.strikes(80 * ONE), strikes, "{motion:?}");
        }

        pair.start = [2_100 * ONE, 0, 0];
        assert!(pair.strikes(80 * ONE));
    }

    /// Both sides of a relation, whatever its state, compute pushes that
    /// add up: the two changes of momentum are opposite, and together the
    /// two bodies make up no more than what is missing between their places.
    /// So any server may solve it.
    #[test]
    fn both_sides_agree() {
        let model = ContactModel { reach: 0, friction: UNIT / 5, up: [0; 3], resting_sq: 40_000 * ONE * ONE };
        let mut h = 1u64;
        let mut next = |span: i64| {
            h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) ^ 0x1234_5678;
            (h >> 24) as i64 % (span * ONE) - span * ONE / 2
        };
        let masses = [1, 1, 10, 100, 1_000];
        let mut pushed = 0;
        for case in 0..10_000usize {
            let start = if case % 100 == 0 { [0; 3] } else { [next(3_000), next(3_000), next(3_000)] };
            let side = |key, n: usize, held| Side {
                key,
                mass: masses[n % 5],
                place: masses[n % 5],
                fixed: false,
                held,
                stopped: false,
                end_pushes: (1 + n as i64 % 3) * PUSH,
                off_pushes: (1 + n as i64 % 4) * PUSH,
            };
            let me = PairState {
                me: side(7, case, case % 2 == 0),
                other: side(1 << 40, case / 5, case % 3 == 0),
                reach: 2_000 * ONE,
                start,
                end: [next(4_000), next(4_000), next(4_000)],
                off: [next(4_000), next(4_000), next(4_000)],
                // Every other case with a push that one holds for the other.
                held: if case % 2 == 1 { [next(600), next(600), next(600)] } else { [0; 3] },
            };
            let other = PairState {
                me: me.other,
                other: me.me,
                start: me.start.map(|v| -v),
                end: me.end.map(|v| -v),
                off: me.off.map(|v| -v),
                held: me.held.map(|v| -v),
                ..me
            };
            // A record only ever makes the push smaller: never longer than
            // without it, never against it (friction is not part of this).
            let (with, without) = (me.momentum(&model, false), PairState { held: [0; 3], ..me }.momentum(&model, false));
            let (w, o) = (with.off.map(|v| v as f64), without.off.map(|v| v as f64));
            let (with_it, squared) = ((0..3).map(|k| w[k] * o[k]).sum::<f64>(), (0..3).map(|k| o[k] * o[k]).sum::<f64>());
            assert!(with_it >= 0.0 && with_it <= squared + 3.0 * squared.sqrt() + 3.0, "case {case}: {w:?} with the record, {o:?} without");
            assert!(without.pushes || !with.pushes, "case {case}: a record started a push");
            let last = case % 2 == 0;
            let (a, b) = (me.momentum(&model, last), other.momentum(&model, last));
            assert_eq!((a.pushes, a.touches), (b.pushes, b.touches));
            for k in 0..3 {
                // The push and, in the last pass, the friction are each
                // rounded to 1/256 unit (by half of it at most).
                let roundings = if last { 2 } else { 1 };
                let (p, q) = (a.off[k] * me.me.mass, b.off[k] * me.other.mass);
                let rounding = (me.me.mass + me.other.mass) * roundings * 3 / 5 + 1;
                assert!((p + q).abs() <= rounding + p.abs() / 100_000, "case {case}: {p} and {q}");
            }
            let (p, q) = (me.places(&model, last), other.places(&model, last));
            assert_eq!(p.touches, q.touches);
            let missing = [me.reach - length(start), i64::MAX];
            for ((p, q), missing) in [(p.start, q.start), (p.end, q.end)].into_iter().zip(missing) {
                assert_eq!(p.is_some(), q.is_some());
                if let (Some(p), Some(q)) = (p, q) {
                    assert_eq!(p.normal, q.normal.map(|v| -v), "case {case}");
                    assert!(p.far >= 0 && q.far >= 0 && p.far + q.far - 1 <= missing, "case {case}");
                    if me.me.mass == me.other.mass {
                        assert_eq!(p.far, q.far, "case {case}");
                    }
                }
            }
            pushed += usize::from(a.pushes);
        }
        assert!(pushed > 1_000, "only {pushed} cases pushed");
    }

    /// The short ways of `together` give the bits of the plain one: few and
    /// many wishes, normals of every direction, also not quite unit ones and
    /// the same one several times, and distances of either sign up to the
    /// farthest push.
    #[test]
    fn one_sum_per_pair_of_wishes() {
        let mut h = 5u64;
        let mut next = |span: i64| {
            h = h.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (h >> 33) as i64 % span - span / 2
        };
        for v in [0, 1, -1, (1 << 29) - 1, 1 << 29, (1 << 29) + 1, -(1 << 29), -(1 << 29) - 1, 3 << 29, -(3 << 29), (1 << 60) + (1 << 29), -(1 << 60) - (1 << 29)] {
            assert_eq!(round_shift(v, UNIT_BITS), round_div(v, UNIT), "{v}");
        }
        let mut alone = 0;
        for case in 0..4_000 {
            let count = [1, 1, 2, 3, 5, 8, 16, 17, 40][case % 9];
            let mut wishes: Vec<Wish> = (0..count)
                .map(|_| {
                    let toward = [next(2_000), next(2_000), next(2_000) | 1];
                    let mut normal = unit(toward).unwrap();
                    // Rounded unit vectors are a few 2^30ths long or short.
                    normal[case % 3] += next(7);
                    Wish { normal, far: if case % 5 == 0 { next(1 << 29) } else { next(40_000) + 20_000 } }
                })
                .collect();
            if case % 4 == 1 && count > 1 {
                wishes[0] = wishes[count - 1];
            }
            if case % 7 == 0 {
                wishes[0].normal = [[UNIT, 0, 0], [0, -UNIT, 0], [0, 0, UNIT]][case % 3];
            }
            alone += usize::from(count == 1 && along(wishes[0].normal, wishes[0].normal) <= UNIT);
            assert_eq!(together(&wishes), together_plainly(&wishes), "case {case}");
        }
        assert!(alone > 100, "only {alone} wishes were divided by exactly one");
        assert_eq!(together(&[]), [0; 3]);
    }

    /// In the hollow of three others each lifts as if it were alone; what
    /// pushes from two sides does not hold the two sides back; and the order
    /// makes no difference.
    #[test]
    fn wishes_in_one_direction_do_not_add_up() {
        let one = Wish { normal: [0, UNIT, 0], far: 100 * ONE };
        assert_eq!(together(&[one]), [0, 25_600, 0]);
        assert_eq!(together(&[one, one, one]).map(|v| (v + 2) / 4 * 4), [0, 25_600, 0]);
        let across = Wish { normal: [UNIT, 0, 0], far: 10 * ONE };
        let against = Wish { normal: [0, -UNIT, 0], far: 40 * ONE };
        assert_eq!(together(&[one, across, against]), [2_560, 15_360, 0]);
        // Three contacts of a tetrahedron: normals 0.816 high.
        let high = 876_706_528; // sqrt(2/3) of UNIT
        let hollow = [[619_925_131, 0], [-309_962_566, 536_870_912], [-309_962_566, -536_870_912]]
            .map(|[x, z]| Wish { normal: [x, high, z], far: part(100 * ONE, high) });
        let lifted = together(&hollow);
        assert!((lifted[1] - 25_600).abs() < 30 && lifted[0].abs() < 30 && lifted[2].abs() < 30, "{lifted:?}");
        assert_eq!(lifted, together(&[hollow[2], hollow[0], hollow[1]]));
    }
}
