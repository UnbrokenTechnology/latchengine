//! Closest distance between two swept spheres' paths (capsule axes).

use crate::fixed::{add, dot, ratio, ratio_wide, scale, sub, Fixed3, UNIT, UNIT_BITS};

/// Two paths whose directions differ by less than about a thousandth of a
/// radian count as parallel: this many bits of the product of their squares.
const PARALLEL_BITS: u32 = 20;

/// Squared distance between segments `A = r + s·d1` and `B = t·d2`
/// (`s, t` from 0 to 1): the axes of two capsules, A's start given as the
/// offset `r` from B's start. Ericson, Real-Time Collision Detection 5.1.9.
pub(crate) fn segment_distance_sq(r: Fixed3, d1: Fixed3, d2: Fixed3) -> i64 {
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let (s, t) = match (a, e) {
        (0, 0) => return dot(r, r),
        (0, _) => (0, ratio(dot(d2, r), e)),
        (_, 0) => (ratio(-dot(d1, r), a), 0),
        _ => {
            let (b, c, f) = (dot(d1, d2), dot(d1, r), dot(d2, r));
            let wide = |x: i64, y: i64| i128::from(x) * i128::from(y);
            let squares = wide(a, e);
            let across = squares - wide(b, b);
            let s = if across > squares >> PARALLEL_BITS { ratio_wide(wide(b, f) - wide(c, e), across) } else { 0 };
            let t = wide(b, s) + (i128::from(f) << UNIT_BITS);
            let end = i128::from(e) << UNIT_BITS;
            if t < 0 {
                (ratio(-c, a), 0)
            } else if t > end {
                (ratio(b - c, a), UNIT)
            } else {
                (s, ratio_wide(t, end))
            }
        }
    };
    let gap = sub(add(r, scale(d1, s)), scale(d2, t));
    dot(gap, gap)
}
