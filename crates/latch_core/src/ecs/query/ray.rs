use super::bounds::Bounds;
use crate::Position;

/// A straight line from one point to another, for "what does this hit".
///
/// It is made of [`Ray::STEPS`] equal steps. A hit is the first step whose
/// point lies in the shape, worked out in whole numbers without rounding, so
/// it is the same on every CPU. A step is at most 40 micrometres long.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub(super) from: [i64; 3],
    pub(super) travel: [i64; 3],
    /// 2^62 / travel, towards zero; 0 on an axis the ray does not move on.
    inverse: [i64; 3],
}

impl Ray {
    pub const STEPS: u32 = 1 << 30;

    pub fn between(from: Position, to: Position) -> Self {
        let from = [from.x, from.y, from.z].map(i64::from);
        let to = [to.x, to.y, to.z].map(i64::from);
        let travel: [i64; 3] = std::array::from_fn(|i| to[i] - from[i]);
        Self {
            from,
            travel,
            inverse: travel.map(|d| if d == 0 { 0 } else { (1i64 << 62) / d }),
        }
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
