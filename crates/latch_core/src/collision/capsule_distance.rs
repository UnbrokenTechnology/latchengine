//! Closest distance between two swept spheres' paths (capsule axes).

use super::vec3::{add, dot, scale, sub};

/// Squared distance between segments `A = r + s·d1` and `B = t·d2`
/// (`s, t` in `[0, 1]`): the axes of two capsules, A's start given as the
/// offset `r` from B's start. Ericson, Real-Time Collision Detection 5.1.9.
pub(crate) fn segment_distance_sq(r: [f32; 3], d1: [f32; 3], d2: [f32; 3]) -> f32 {
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let f = dot(d2, r);
    const EPS: f32 = 1e-6;
    let (s, t);
    if a <= EPS && e <= EPS {
        return dot(r, r);
    }
    if a <= EPS {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= EPS {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            let mut s0 = if denom > EPS * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    let gap = sub(add(r, scale(d1, s)), scale(d2, t));
    dot(gap, gap)
}
