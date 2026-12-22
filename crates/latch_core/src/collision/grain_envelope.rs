//! Keep a grain's end point near the path its contacts were found for.

use crate::fixed::{add, dot, ratio, scale, sub, unit, Fixed3, UNIT};

/// Move `off` (end offset from the start) to the nearest point within
/// `radius` of the segment `0..disp` (the predicted path) if it is farther.
///
/// Contacts are listed for paths that come within diameter + margin of each
/// other. If every grain's path stays within margin / 2 of its predicted
/// path, no pair that was not listed can touch, so nothing passes through a
/// grain it never saw. Velocity is not touched: momentum taken from a hit
/// carries on next tick, when the contacts are searched along it.
#[inline]
pub(crate) fn keep_in_envelope(off: Fixed3, disp: Fixed3, radius: i64) -> Fixed3 {
    let len_sq = dot(disp, disp);
    let nearest = if len_sq > 0 { scale(disp, ratio(dot(off, disp), len_sq)) } else { [0; 3] };
    let away = sub(off, nearest);
    if dot(away, away) <= radius * radius {
        return off;
    }
    // Rounded towards the path, so the result is inside the radius.
    unit(away).map_or(nearest, |n| add(nearest, n.map(|c| c * radius / UNIT)))
}
