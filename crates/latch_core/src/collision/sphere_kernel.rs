//! Per-grain contact response of the region resolver.

use super::{GrainMotion, SphereParams};

/// Push one grain out of its neighbours and update its velocity.
///
/// Moves only `grain`: each contact removes half of the overlap, cancels the
/// approaching normal velocity and damps the tangential one. Then the grain
/// is clamped to the box walls, damped, and rounded back to integer units.
/// `jitter_sign` (±1) breaks ties when grains are stacked exactly on an
/// axis. f32 maths on offsets from the grain's own position, so precision
/// does not depend on where in the world the grain is.
pub fn resolve_grain(
    params: &SphereParams,
    grain: GrainMotion,
    jitter_sign: f32,
    neighbours: impl IntoIterator<Item = [i32; 3]>,
) -> GrainMotion {
    let diameter = params.diameter as f32;
    let mut off = [0.0f32; 3];
    let mut vel = grain.vel.map(f32::from);

    for neighbour in neighbours {
        let d = [0, 1, 2].map(|a| (grain.pos[a] as f32 - neighbour[a] as f32) + off[a]);
        let dist_sq = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if dist_sq <= 1.0 {
            continue;
        }
        let dist = dist_sq.sqrt();
        let penetration = diameter - dist;
        if penetration <= 0.0 {
            continue;
        }
        let n = d.map(|v| v / dist);
        for a in 0..3 {
            off[a] += n[a] * penetration * 0.5;
        }
        // Stacked exactly on one axis: nudge sideways so the stack can fall.
        let eps = params.axis_jitter_epsilon;
        let on_axis = [0, 1, 2].map(|a| n[a].abs() <= eps);
        if on_axis.iter().filter(|&&b| b).count() == 2 {
            let free = (0..3).find(|&a| !on_axis[a]).unwrap_or(1);
            off[(free + 1) % 3] += jitter_sign * params.axis_jitter_push;
        }

        let rel = vel[0] * n[0] + vel[1] * n[1] + vel[2] * n[2];
        if rel < 0.0 {
            for a in 0..3 {
                vel[a] -= n[a] * rel;
            }
        }
        let normal_part = vel[0] * n[0] + vel[1] * n[1] + vel[2] * n[2];
        for a in 0..3 {
            let tangent = vel[a] - n[a] * normal_part;
            vel[a] -= tangent * params.tangent_friction;
        }
    }

    let mut pos = [0i32; 3];
    for a in 0..3 {
        let p = i64::from(grain.pos[a]) + off[a].round() as i64;
        let (lo, hi) = (i64::from(params.walls.min[a]), i64::from(params.walls.max[a]));
        if p < lo {
            pos[a] = lo as i32;
            vel[a] = vel[a].max(0.0);
        } else if p > hi {
            pos[a] = hi as i32;
            vel[a] = vel[a].min(0.0);
        } else {
            pos[a] = p as i32;
        }
        vel[a] *= params.linear_damping;
    }
    GrainMotion { pos, vel: vel.map(round_to_i16) }
}

#[inline]
fn round_to_i16(value: f32) -> i16 {
    value.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
}
