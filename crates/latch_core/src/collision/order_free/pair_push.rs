//! What one relation does to one of its two bodies in one pass.

use super::fixed::{to_fixed, Fixed3};
use crate::collision::fallback_normal::fallback_normal;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{add, dot, scale, sub};

/// Two related bodies as the previous pass left them, seen from one side.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PairState {
    /// This body's (shifted) start minus the other's.
    pub start: [f32; 3],
    /// This body's displacement minus the other's.
    pub motion: [f32; 3],
    pub keys: (u64, u64),
    /// The other body sleeps: this one takes the whole correction.
    pub other_fixed: bool,
    /// Relations pushing each body's start, and each body's end (this, other).
    pub start_pushes: (u32, u32),
    pub end_pushes: (u32, u32),
}

/// The relation's push on this body. The other body, computing the same
/// relation from its side, gets the exact opposite (when both shares are
/// equal) or the complementary share.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PairPush {
    /// Moves the start out of an overlap (gives no velocity).
    pub start: Fixed3,
    /// Moves the end point (gives velocity).
    pub end: Fixed3,
    pub pushes_start: bool,
    pub pushes_end: bool,
    /// The two bodies touch at some moment of the tick.
    pub touches: bool,
}

impl PairState {
    /// Solve the relation. `last`: the final pass, which adds friction.
    ///
    /// A body pushed by `n` relations at once would overshoot if each acted
    /// alone, so each relation corrects `1 / (w·n + w'·n')` of its error,
    /// `w` and `w'` being the two bodies' shares (mass splitting, Tonge et
    /// al. 2012). Both sides use the same number, so a push and its
    /// counter-push stay equal.
    #[inline]
    pub fn solve(&self, model: &ContactModel, last: bool) -> PairPush {
        let mut out = PairPush::default();
        let dist_sq = dot(self.start, self.start);
        let dist = dist_sq.sqrt();
        if dist_sq < model.reach * model.reach {
            let n = self.unit(self.start);
            let (mine, split) = self.shares(model, n, self.start_pushes, true);
            out.start = to_fixed(scale(n, (model.reach - dist) * mine / split));
            out.pushes_start = true;
        }
        let Some((_, at)) = first_touch(self.start, self.motion, model.reach) else {
            return out;
        };
        out.touches = true;
        let n = self.unit(at);
        let resting = dot(self.motion, self.motion) <= model.resting_sq;
        let (mine, split) = self.shares(model, n, self.end_pushes, resting);
        // A pair overlapping at the start may not get closer; removing that
        // overlap is the start push's job.
        let target = model.reach.min(dist);
        let error = target - dot(add(self.start, self.motion), n);
        let mut push = [0.0; 3];
        if error > 0.0 {
            push = scale(n, error * mine / split);
            out.pushes_end = true;
        }
        if last {
            let tangent = sub(self.motion, scale(n, dot(self.motion, n)));
            push = sub(push, scale(tangent, mine * model.friction.min(1.0 / split)));
        }
        out.end = to_fixed(push);
        out
    }

    /// This body's share of the correction, and the number of relations the
    /// correction is split over. In a resting contact the upper body takes
    /// more, all of it within 60° of vertical; otherwise the two split it.
    #[inline]
    fn shares(&self, model: &ContactModel, n: [f32; 3], pushes: (u32, u32), resting: bool) -> (f32, f32) {
        let height = if resting { (2.0 * dot(n, model.up)).clamp(-1.0, 1.0) } else { 0.0 };
        let (mine, other) =
            if self.other_fixed { (1.0, 0.0) } else { (0.5 + 0.5 * height, 0.5 - 0.5 * height) };
        (mine, mine * pushes.0.max(1) as f32 + other * pushes.1.max(1) as f32)
    }

    #[inline]
    fn unit(&self, v: [f32; 3]) -> [f32; 3] {
        let len = dot(v, v).sqrt();
        if len > 1e-3 { scale(v, 1.0 / len) } else { fallback_normal(self.keys.0, self.keys.1) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both sides of a relation, whatever its state, compute the same push
    /// with opposite signs: any server may solve it.
    #[test]
    fn both_sides_get_opposite_pushes() {
        let model = ContactModel { reach: 2_000.0, friction: 0.2, up: [0.0; 3], resting_sq: 40_000.0 };
        let mut h = 1u64;
        let mut next = |span: f32| {
            h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) ^ 0x1234_5678;
            ((h >> 40) as f32 / 16_777_216.0 - 0.5) * span
        };
        let mut pushed = 0;
        for case in 0..10_000 {
            let start = if case % 100 == 0 { [0.0; 3] } else { [next(3_000.0), next(3_000.0), next(3_000.0)] };
            let me = PairState {
                start,
                motion: [next(4_000.0), next(4_000.0), next(4_000.0)],
                keys: (7, 1 << 40),
                other_fixed: false,
                start_pushes: (case % 5, case % 7),
                end_pushes: (case % 3, case % 11),
            };
            let other = PairState {
                start: me.start.map(|v| -v),
                motion: me.motion.map(|v| -v),
                keys: (me.keys.1, me.keys.0),
                start_pushes: (me.start_pushes.1, me.start_pushes.0),
                end_pushes: (me.end_pushes.1, me.end_pushes.0),
                ..me
            };
            let (a, b) = (me.solve(&model, case % 2 == 0), other.solve(&model, case % 2 == 0));
            assert_eq!(a.start, b.start.map(|v| -v), "case {case}");
            assert_eq!(a.end, b.end.map(|v| -v), "case {case}");
            pushed += usize::from(a.pushes_end);
        }
        assert!(pushed > 1_000, "only {pushed} cases pushed");
    }
}
