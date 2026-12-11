//! Per-grain contact response shared by every resolver.

use super::{DiscParams, GrainMotion};

/// Push one grain out of its neighbours and update its velocity.
///
/// Moves only `grain`: each contact removes half of the overlap, cancels the
/// approaching normal velocity and damps the tangential one. Then the grain
/// is clamped to the walls and floor, damped, and rounded back to integer
/// units. `jitter_sign` (±1) breaks ties when grains are stacked exactly on
/// an axis. Uses f32 maths; the target is fixed point (see the PR notes).
pub fn resolve_grain(
    params: &DiscParams,
    grain: GrainMotion,
    jitter_sign: f32,
    neighbours: impl IntoIterator<Item = [i32; 2]>,
) -> GrainMotion {
    let diameter = params.diameter as f32;
    let mut pos_x = grain.pos[0] as f32;
    let mut pos_y = grain.pos[1] as f32;
    let mut vel_x = grain.vel[0] as f32;
    let mut vel_y = grain.vel[1] as f32;

    for neighbour in neighbours {
        let dx = pos_x - neighbour[0] as f32;
        let dy = pos_y - neighbour[1] as f32;
        let dist_sq = dx.mul_add(dx, dy * dy);
        if dist_sq <= 1.0 {
            continue;
        }
        let dist = dist_sq.sqrt();
        let penetration = diameter - dist;
        if penetration <= 0.0 {
            continue;
        }

        let normal_x = dx / dist;
        let normal_y = dy / dist;
        let correction = penetration * 0.5;
        pos_x += normal_x * correction;
        pos_y += normal_y * correction;

        if normal_x.abs() <= params.axis_jitter_epsilon {
            pos_x += jitter_sign * params.axis_jitter_push;
        } else if normal_y.abs() <= params.axis_jitter_epsilon {
            pos_y += jitter_sign * params.axis_jitter_push;
        }

        let rel_vel = vel_x * normal_x + vel_y * normal_y;
        if rel_vel < 0.0 {
            vel_x -= normal_x * rel_vel;
            vel_y -= normal_y * rel_vel;
        }

        let tangent_x = -normal_y;
        let tangent_y = normal_x;
        let rel_tangent = vel_x * tangent_x + vel_y * tangent_y;
        if rel_tangent.abs() > f32::EPSILON {
            let friction_impulse = rel_tangent * params.tangent_friction;
            vel_x -= tangent_x * friction_impulse;
            vel_y -= tangent_y * friction_impulse;
        }
    }

    let (min_x, max_x, floor) = (params.min_x as f32, params.max_x as f32, params.floor_y as f32);
    if pos_x < min_x {
        pos_x = min_x;
        vel_x = 0.0;
    } else if pos_x > max_x {
        pos_x = max_x;
        vel_x = 0.0;
    }
    if pos_y < floor {
        pos_y = floor;
        if vel_y < 0.0 {
            vel_y = 0.0;
        }
    }

    vel_x *= params.linear_damping;
    vel_y *= params.linear_damping;

    GrainMotion {
        pos: [pos_x.round() as i32, pos_y.round() as i32],
        vel: [round_to_i16(vel_x), round_to_i16(vel_y)],
    }
}

#[inline]
fn round_to_i16(value: f32) -> i16 {
    value.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
}
