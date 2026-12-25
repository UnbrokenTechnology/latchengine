//! Which sleeping bodies wake next tick.

use super::body::Body;
use super::memory::filled;
use super::relations::{reach, Relations};
use super::solver::{most_at_rest, Solved};
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, offset, sub};
use crate::collision::{SphereParams, REST_WOKEN};

/// Only an explicit support wave continues through the pile.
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

/// What `find_woken` works in, kept from tick to tick.
#[derive(Default)]
pub(crate) struct WakeMemory {
    woken: Vec<Wake>,
    reached: Vec<bool>,
    /// The bodies a support wave has come to, and those it comes to next.
    front: Vec<u32>,
    next: Vec<u32>,
}

#[cfg(test)]
impl WakeMemory {
    pub fn scribble(&mut self) {
        let Self { woken, reached, front, next } = self;
        *woken = vec![Wake::Support; 9];
        *reached = vec![true; 9];
        [front, next].into_iter().for_each(|list| *list = vec![2; 9]);
    }
}

/// Wake when remaining fixed would ignore a strike, keep a contact
/// compressed beyond its rest allowance or leave a body unsupported.
/// Strikes act during the passes. A local contact wakes only its neighbour.
///
/// A floor change or an explicit wake also starts a support wave. Cross
/// still-awake intermediates too. Limit each wave to the ordinary pass
/// count so it cannot read beyond the border copies.
pub(crate) fn find_woken<'m>(bodies: &[Body], relations: &Relations, solved: &Solved, params: &SphereParams, hops: usize, memory: &'m mut WakeMemory) -> &'m [Wake] {
    let WakeMemory { woken, reached, front, next } = memory;
    let woken = filled(woken, bodies.len(), Wake::None);
    if params.sleep.ticks == 0 || !bodies.iter().any(|b| b.asleep) {
        return woken;
    }
    let gravity = params.gravity.map(f32::from);
    front.clear();
    front.extend((0..bodies.len() as u32).filter(|&i| bodies[i as usize].wakes_above));
    let reached = filled(reached, bodies.len(), false);
    for _ in 0..hops {
        next.clear();
        for &i in &*front {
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
        std::mem::swap(front, next);
    }
    for (i, body) in bodies.iter().enumerate() {
        let step = solved.step_before_last(i);
        if body.asleep && step == [0.0; 3] {
            continue;
        }
        let squeezed = !body.asleep && is_squeezed(i, bodies, relations, params);
        for &j in relations.of(i) {
            let other = &bodies[j as usize];
            if !other.asleep {
                continue;
            }
            let apart = offset(other.motion.pos, body.motion.pos);
            let distance = reach(body, other);
            let limit = if squeezed { 0.0 } else { most_at_rest(body, other, params) };
            // Losing this support need not bring down the stack.
            // Recheck what rests on the sleeper when it actually moves.
            let withdrawn = can_land(apart, gravity, distance) && !can_land(sub(apart, step), gravity, distance);
            if withdrawn || distance - dot(apart, apart).sqrt() > limit {
                woken[j as usize] = woken[j as usize].max(Wake::Contact);
            }
        }
    }
    woken
}

fn supports(below: &Body, above: &Body, gravity: [f32; 3]) -> bool {
    can_land(offset(above.motion.pos, below.motion.pos), gravity, reach(above, below))
}

/// Would one free step under gravity encounter this support?
fn can_land(apart: [f32; 3], gravity: [f32; 3], distance: f32) -> bool {
    dot(apart, gravity) < 0.0 && first_touch(apart, gravity, distance).is_some()
}

/// How far two bodies overlap at the start of the tick.
pub(super) fn overlap(a: &Body, b: &Body) -> f32 {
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
            linear_damping: crate::Fraction::ALL,
            tangent_friction: crate::Fraction::NONE,
            sleep: SleepParams::OFF,
        };
        let body = |key, y| {
            let motion = GrainMotion { pos: [0, y, 0], vel: [0; 3], rest: 0, frac: [0; 3] };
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
