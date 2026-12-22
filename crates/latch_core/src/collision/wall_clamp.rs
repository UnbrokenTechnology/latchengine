//! Keep a grain's end point inside the box walls.

use super::grain_envelope::keep_in_envelope;
use super::BoxWalls;
use crate::fixed::{ratio, scale, Fixed3, LENGTH_BITS, ONE, UNIT};

/// How far the walls bring back a grain that is outside them, per axis and
/// tick: 2^20 units (10 m). Whatever can meet it stays within the range of
/// [`crate::fixed::dot`].
const FARTHEST_BACK: i64 = ONE << 20;

/// Clamp the end point `origin + off` into the walls axis by axis (the
/// grain slides along a wall it hits). If sliding would leave the grain's
/// envelope (`keep_in_envelope` around `disp`), stop it on its path at the
/// first wall instead. `origin` is the stored start, `off` the end offset
/// from it. Returns the new offset.
pub(crate) fn clamp_to_walls(origin: [i32; 3], off: Fixed3, disp: Fixed3, walls: &BoxWalls, envelope: i64) -> Fixed3 {
    let inside = |off: Fixed3| {
        [0, 1, 2].map(|a| {
            let limit = |wall: i32| (i64::from(wall) - i64::from(origin[a])) << LENGTH_BITS;
            off[a].clamp(limit(walls.min[a]).min(FARTHEST_BACK), limit(walls.max[a]).max(-FARTHEST_BACK))
        })
    };
    let clamped = inside(off);
    if clamped == off || keep_in_envelope(clamped, disp, envelope) == clamped {
        return clamped;
    }
    let first_hit = (0..3)
        .filter(|&a| clamped[a] != off[a] && off[a] != 0)
        .map(|a| ratio(clamped[a] * off[a].signum(), off[a].abs()))
        .min();
    inside(scale(off, first_hit.unwrap_or(UNIT)))
}
