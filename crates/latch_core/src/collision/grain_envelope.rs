//! Keep a grain's end point near the path its contacts were found for.

use super::vec3::{add, dot, scale, sub};

/// Move `off` (end offset from the start) to the nearest point within
/// `radius` of the segment `0..disp` (the predicted path) if it is farther.
///
/// Contacts are listed for paths that come within diameter + margin of each
/// other. If every grain's path stays within margin / 2 of its predicted
/// path, no pair that was not listed can touch, so nothing passes through a
/// grain it never saw. Velocity is not touched: momentum taken from a hit
/// carries on next tick, when the contacts are searched along it.
#[inline]
pub(crate) fn keep_in_envelope(off: [f32; 3], disp: [f32; 3], radius: f32) -> [f32; 3] {
    let len_sq = dot(disp, disp);
    let t = if len_sq > 0.0 { (dot(off, disp) / len_sq).clamp(0.0, 1.0) } else { 0.0 };
    let nearest = scale(disp, t);
    let away = sub(off, nearest);
    let dist_sq = dot(away, away);
    if dist_sq <= radius * radius {
        return off;
    }
    add(nearest, scale(away, radius / dist_sq.sqrt()))
}
