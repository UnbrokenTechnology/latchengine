//! Which sleeping bodies wake next tick.

use super::body::Body;
use super::relations::{reach, Relations};
use super::solver::{most_at_rest, Solved};
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, offset};
use crate::collision::{SphereParams, REST_WOKEN};

/// Only a lost support continues the wake through the supported pile.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Wake {
    None,
    Contact,
    Support,
}

impl Wake {
    pub(super) fn rest(self, sleeping_rest: u16) -> u16 {
        match self {
            Self::None => sleeping_rest,
            Self::Contact => 0,
            Self::Support => REST_WOKEN,
        }
    }
}

/// A sleeping body wakes next tick if
/// * an awake body moved more than `wake_speed` and swept into it or
///   was supporting it at the start of the tick, or
/// * it rests, through a chain of at most `hops` relations going up, on a
///   body that was woken, or
/// * it overlaps an awake body beyond the resting tolerance, or it
///   overlaps an awake body already squeezed by another awake body.
///   Waking lets the sleeper yield and relieve the compression.
///
/// The default solver wakes a whole pile in the tick its support goes. That
/// reaches any distance in one tick, which no fixed depth of border copies
/// could cover, so here waking climbs `hops` bodies per tick, as far as
/// pushes travel.
pub(crate) fn find_woken(bodies: &[Body], relations: &Relations, solved: &Solved, params: &SphereParams, hops: usize) -> Vec<Wake> {
    let mut woken = vec![Wake::None; bodies.len()];
    if params.sleep.ticks == 0 || !bodies.iter().any(|b| b.asleep) {
        return woken;
    }
    let gravity = params.gravity.map(f32::from);
    let mut frontier: Vec<u32> = (0..bodies.len() as u32).filter(|&i| bodies[i as usize].wakes_above).collect();
    let mut reached = vec![false; bodies.len()];
    for _ in 0..hops {
        let mut next = Vec::new();
        for &i in &frontier {
            for &j in relations.of(i as usize) {
                let (below, above) = (&bodies[i as usize], &bodies[j as usize]);
                if supports(below, above, gravity) && !std::mem::replace(&mut reached[j as usize], true) {
                    if bodies[j as usize].asleep {
                        woken[j as usize] = Wake::Support;
                    }
                    next.push(j);
                }
            }
        }
        frontier = next;
    }
    for (i, body) in bodies.iter().enumerate() {
        let Some(step) = solved.disturbing_step(i, body, params) else { continue };
        for &j in relations.of(i) {
            let other = &bodies[j as usize];
            if other.asleep {
                let wake = if supports(body, other, gravity) {
                    Wake::Support
                } else if first_touch(offset(body.motion.pos, other.motion.pos), step, reach(body, other)).is_some() {
                    Wake::Contact
                } else {
                    Wake::None
                };
                woken[j as usize] = woken[j as usize].max(wake);
            }
        }
    }
    for (i, body) in bodies.iter().enumerate().filter(|(_, body)| !body.asleep) {
        let squeezed = is_squeezed(i, bodies, relations, params);
        for &j in relations.of(i) {
            let other = &bodies[j as usize];
            if other.asleep {
                let limit = if squeezed { 0.0 } else { most_at_rest(body, other, params) };
                if overlap(body, other) > limit {
                    woken[j as usize] = woken[j as usize].max(Wake::Contact);
                }
            }
        }
    }
    woken
}

fn supports(below: &Body, above: &Body, gravity: [f32; 3]) -> bool {
    let apart = offset(above.motion.pos, below.motion.pos);
    dot(apart, gravity) < 0.0 && first_touch(apart, gravity, reach(above, below)).is_some()
}

/// How far two bodies overlap at the start of the tick.
fn overlap(a: &Body, b: &Body) -> f32 {
    let apart = offset(a.motion.pos, b.motion.pos);
    reach(a, b) - dot(apart, apart).sqrt()
}

/// An awake body that began the tick pressed into another awake one by more
/// than a resting pair may be.
fn is_squeezed(i: usize, bodies: &[Body], relations: &Relations, params: &SphereParams) -> bool {
    let body = &bodies[i];
    relations.of(i).iter().any(|&j| {
        let other = &bodies[j as usize];
        !other.asleep && overlap(body, other) > most_at_rest(body, other, params)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upward_wakes_follow_supports() {
        use crate::collision::{BoxWalls, GrainMotion, SleepParams, SphereBody};

        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: 1.0,
            tangent_friction: 0.0,
            sleep: SleepParams::OFF,
        };
        let body = |key, y| {
            let motion = GrainMotion { pos: [0, y, 0], vel: [0; 3], rest: 0 };
            Body::new(key, motion, SphereBody { diameter: 2_000, mass: 1 }, false, &params)
        };
        let gravity = params.gravity.map(f32::from);
        let below = body(1, 0);
        assert!(supports(&below, &body(2, 2_000), gravity));
        assert!(supports(&below, &body(2, 2_001), gravity));
        assert!(!supports(&below, &body(2, 2_100), gravity));
        assert!(!supports(&below, &body(2, -2_000), gravity));
    }
}
