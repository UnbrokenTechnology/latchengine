//! Which sleeping bodies wake next tick.

use super::body::Body;
use super::relations::{reach, Relations};
use super::solver::{most_at_rest, Solved};
use crate::collision::vec3::{dot, offset};
use crate::collision::SphereParams;

/// A sleeping body wakes next tick if
/// * an awake body related to it moved more than `wake_speed`, or
/// * it rests, through a chain of at most `hops` relations going up, on a
///   body that was woken, or
/// * it touches a body that is squeezed: one that began the tick pressed into
///   another awake one. A sleeper does not give way to what leans on it, so
///   the squeezed body could never get out.
///
/// The default solver wakes a whole pile in the tick its support goes. That
/// reaches any distance in one tick, which no fixed depth of border copies
/// could cover, so here waking climbs `hops` bodies per tick, as far as
/// pushes travel.
pub(crate) fn find_woken(bodies: &[Body], relations: &Relations, solved: &Solved, params: &SphereParams, hops: usize) -> Vec<bool> {
    let mut woken = vec![false; bodies.len()];
    if params.sleep.ticks == 0 || !bodies.iter().any(|b| b.asleep) {
        return woken;
    }
    let up = params.gravity.map(|g| -i64::from(g));
    let mut frontier: Vec<u32> = (0..bodies.len() as u32).filter(|&i| bodies[i as usize].wakes_above).collect();
    let mut reached = vec![false; bodies.len()];
    for _ in 0..hops {
        let mut next = Vec::new();
        for &i in &frontier {
            for &j in relations.of(i as usize) {
                let (below, above) = (&bodies[i as usize].motion.pos, &bodies[j as usize].motion.pos);
                let height: i64 = (0..3).map(|a| (i64::from(above[a]) - i64::from(below[a])) * up[a]).sum();
                // The margin includes gaps a new strike might close. A
                // possible future contact cannot carry a load at rest.
                if height > 0 && !reached[j as usize] && overlap(&bodies[i as usize], &bodies[j as usize]) >= 0.0 {
                    reached[j as usize] = true;
                    woken[j as usize] = bodies[j as usize].asleep;
                    next.push(j);
                }
            }
        }
        frontier = next;
    }
    for i in (0..bodies.len()).filter(|&i| solved.disturbs(i, &bodies[i], params)) {
        for &j in relations.of(i) {
            woken[j as usize] |= bodies[j as usize].asleep;
        }
    }
    // Without a wave across the gaps, a sleeper pressed too deeply
    // by an awake body needs to hear from that contact directly.
    for i in (0..bodies.len()).filter(|&i| !bodies[i].asleep) {
        let squeezed = is_squeezed(i, bodies, relations, params);
        for &j in relations.of(i) {
            let other = &bodies[j as usize];
            if other.asleep {
                let allowed = if squeezed { 0.0 } else { most_at_rest(&bodies[i], other, params) };
                woken[j as usize] |= overlap(&bodies[i], other) > allowed;
            }
        }
    }
    woken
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
    !body.asleep && relations.of(i).iter().any(|&j| {
        let other = &bodies[j as usize];
        !other.asleep && overlap(body, other) > most_at_rest(body, other, params)
    })
}
