//! Which sleeping bodies wake next tick.

use super::body::Body;
use super::relations::Relations;
use super::solver::Solved;
use crate::collision::SphereParams;

/// A sleeping body wakes next tick if
/// * an awake body related to it moved more than `wake_speed`, or
/// * it rests, through a chain of at most `hops` relations going up, on a
///   body that was woken.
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
                if height > 0 && !std::mem::replace(&mut reached[j as usize], true) {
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
    woken
}
