//! First moment two moving spheres touch during a tick.

use crate::fixed::{add, dot, ratio, scale, sqrt_wide, Fixed3};

/// When and where two spheres first touch while moving linearly over the
/// tick. `s` is the start offset of A from B, `q` the displacement of A
/// relative to B over the tick, `reach` the centre distance of touching
/// (sum of radii).
///
/// Returns `(t, centre offset at t)`, with `t` in `0..=UNIT`; `t = 0` when
/// they already touch or overlap at the start. `None` when they never come
/// within `reach` during the tick.
#[inline]
pub(crate) fn first_touch(s: Fixed3, q: Fixed3, reach: i64) -> Option<(i64, Fixed3)> {
    let c = dot(s, s) - reach * reach;
    if c <= 0 {
        return Some((0, s));
    }
    let closing = -dot(s, q);
    if closing <= 0 {
        return None; // not approaching
    }
    let a = dot(q, q);
    let disc = i128::from(closing) * i128::from(closing) - i128::from(a) * i128::from(c);
    if disc < 0 {
        return None; // closest approach stays beyond reach
    }
    if c > closing && i128::from(c - closing) * i128::from(c - closing) > disc {
        return None; // would touch after this tick; mostly decided here, without a root
    }
    // The first root of a t^2 - 2 closing t + c, in the form that subtracts
    // nothing: two nearly equal terms would lose the small times.
    let along = closing + sqrt_wide(disc);
    if c > along {
        return None; // would touch after this tick
    }
    let t = ratio(c, along);
    Some((t, add(s, scale(q, t))))
}
