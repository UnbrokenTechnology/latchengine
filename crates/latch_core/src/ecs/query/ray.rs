use super::bounds::Bounds;
use super::{Limits, LookRange};
use crate::Position;

/// A straight line from one point toward another, for "what does this hit".
///
/// It is made of [`Ray::STEPS`] equal steps. A hit is the first step whose
/// point lies in the shape, worked out in whole numbers without rounding, so
/// it is the same on every CPU. A step is at most 20 micrometers long.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub(super) from: [i64; 3],
    pub(super) travel: [i64; 3],
    /// 2^62 / travel, toward zero; 0 on an axis the ray does not move on.
    inverse: [i64; 3],
    /// How long a ray of its range may be.
    #[cfg(debug_assertions)]
    range: i32,
}

impl Ray {
    pub const STEPS: u32 = 1 << 30;

    /// From one place to another, or as far toward it as the range `R` goes:
    /// `Ray::within::<Sight>(eye, target)`.
    pub fn within<R: LookRange>(from: Position, to: Position) -> Self {
        let from = [from.x, from.y, from.z].map(i64::from);
        let to = [to.x, to.y, to.z].map(i64::from);
        let travel = shorten(std::array::from_fn(|i| to[i] - from[i]), R::LIMIT);
        Self {
            from,
            travel,
            inverse: travel.map(|d| if d == 0 { 0 } else { (1i64 << 62) / d }),
            #[cfg(debug_assertions)]
            range: R::LIMIT,
        }
    }

    /// In a debug build, panic if this ray may go farther than the systems
    /// of the game look.
    #[inline]
    pub(super) fn check(&self, _limits: Option<Limits>) {
        #[cfg(debug_assertions)]
        Limits::check_look(_limits, self.range);
    }

    /// The point `step` steps along, rounded down to whole units.
    pub fn at(&self, step: u32) -> Position {
        let [x, y, z] = std::array::from_fn(|i| {
            let moved = i128::from(self.travel[i]) * i128::from(step);
            (self.from[i] + (moved >> 30) as i64) as i32
        });
        Position { x, y, z }
    }

    /// Steps between which the ray may be in the box: never too few, at
    /// most a few steps too many. `None`: it certainly misses.
    #[inline]
    pub(super) fn span(&self, bounds: &Bounds) -> Option<(i64, i64)> {
        let (mut enter, mut leave) = (0i64, i64::from(Self::STEPS));
        for i in 0..3 {
            let lo = i64::from(bounds.lo[i]) - self.from[i];
            let hi = i64::from(bounds.hi[i]) - self.from[i];
            if self.travel[i] == 0 {
                if lo > 0 || hi < 0 {
                    return None;
                }
                continue;
            }
            // |d| < 2^32 and the inverse is off by less than one, so each
            // product shifted down is off by less than two steps.
            let step = |d: i64| ((i128::from(d) * i128::from(self.inverse[i])) >> 32) as i64;
            let (a, b) = (step(lo), step(hi));
            enter = enter.max(a.min(b) - 2);
            leave = leave.min(a.max(b) + 2);
        }
        (enter <= leave).then_some((enter, leave))
    }
}

/// `travel`, or the part of it that is `limit` units long. Rounded toward
/// zero, so it is never longer.
fn shorten(travel: [i64; 3], limit: i32) -> [i64; 3] {
    let squared: u128 = travel
        .iter()
        .map(|d| u128::from(d.unsigned_abs()).pow(2))
        .sum();
    let limit = u128::from(limit.unsigned_abs());
    if squared <= limit * limit {
        return travel;
    }
    let root = squared.isqrt();
    let length = root + u128::from(root * root < squared);
    travel.map(|d| (i128::from(d) * limit as i128 / length as i128) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_is_as_long_as_its_range_at_most() {
        let length = |t: [i64; 3]| t.iter().map(|d| i128::from(*d).pow(2)).sum::<i128>();
        // As long as the range: not touched.
        assert_eq!(shorten([3, 0, -4], 5), [3, 0, -4]);
        assert_eq!(shorten([6, 0, -8], 5), [3, 0, -4]);
        assert_eq!(shorten([0; 3], 1), [0; 3]);
        let far = i64::from(u32::MAX);
        for travel in [[far; 3], [-far, far, 1], [far, 0, 0], [7, -11, 100_003]] {
            for limit in [1, 99, 100_000, i32::MAX] {
                let short = shorten(travel, limit);
                let most = i128::from(limit).pow(2);
                assert!(length(short) <= most);
                if length(travel) > most {
                    // One more unit on every axis would be too long.
                    let more = std::array::from_fn(|i| short[i] + travel[i].signum());
                    assert!(length(more) >= most, "{travel:?} {limit}");
                }
            }
        }
    }
}
