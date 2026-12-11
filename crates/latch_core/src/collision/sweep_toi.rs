//! First moment two moving spheres touch during a tick.

use super::vec3::{dot, scale, add};

/// When and where two spheres first touch while moving linearly over the
/// tick. `s` is the start offset of A from B, `q` the displacement of A
/// relative to B over the tick, `reach` the centre distance of touching
/// (sum of radii).
///
/// Returns `(t, centre offset at t)`, with `t` in `[0, 1]`; `t = 0` when
/// they already touch or overlap at the start. `None` when they never come
/// within `reach` during the tick.
#[inline]
pub(crate) fn first_touch(s: [f32; 3], q: [f32; 3], reach: f32) -> Option<(f32, [f32; 3])> {
    let c = dot(s, s) - reach * reach;
    if c <= 0.0 {
        return Some((0.0, s));
    }
    let b = dot(s, q);
    if b >= 0.0 {
        return None; // not approaching
    }
    let a = dot(q, q);
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None; // closest approach stays beyond reach
    }
    let t = (-b - disc.sqrt()) / a;
    if t > 1.0 {
        return None; // would touch after this tick
    }
    Some((t, add(s, scale(q, t))))
}
