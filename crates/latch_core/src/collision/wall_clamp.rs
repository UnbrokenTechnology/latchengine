//! Keep a grain's end point inside the box walls.

use super::grain_envelope::keep_in_envelope;
use super::BoxWalls;

/// Clamp the end point `origin + off` into the walls axis by axis (the
/// grain slides along a wall it hits). If sliding would leave the grain's
/// envelope (`keep_in_envelope` around `disp`), stop it on its path at the
/// first wall instead. `origin` is the stored start, `off` the end offset
/// from it. Returns the new offset.
pub(crate) fn clamp_to_walls(origin: [i32; 3], off: [f32; 3], disp: [f32; 3], walls: &BoxWalls, envelope: f32) -> [f32; 3] {
    let mut clamped = off;
    let mut first_hit = 1.0f32;
    let mut hit = false;
    for a in 0..3 {
        let end = origin[a] as f64 + f64::from(off[a]);
        let wall = (end.clamp(f64::from(walls.min[a]), f64::from(walls.max[a]))) - origin[a] as f64;
        if wall as f32 == off[a] {
            continue;
        }
        hit = true;
        clamped[a] = wall as f32;
        if off[a] != 0.0 {
            first_hit = first_hit.min((clamped[a] / off[a]).clamp(0.0, 1.0));
        }
    }
    if !hit || keep_in_envelope(clamped, disp, envelope) == clamped {
        return clamped;
    }
    let stopped = off.map(|v| v * first_hit);
    [0, 1, 2].map(|a| {
        let end = origin[a] as f64 + f64::from(stopped[a]);
        (end.clamp(f64::from(walls.min[a]), f64::from(walls.max[a])) - origin[a] as f64) as f32
    })
}
