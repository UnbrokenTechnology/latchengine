//! Give the ordinary passes a starting impulse for a strike on a network
//! of nearby bodies. Partition by nearest strike so no body spends its
//! momentum twice. The partition lasts only for this initial estimate.

use super::body::Body;
use super::fixed::{to_f32, to_fixed};
use super::light_body::is_light_for;
use super::memory::filled;
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, offset};
use glam::DVec3;
use rayon::prelude::*;

// One hop to identify strikes. A front travels R hops. Each member
// needs the partition out to R from its root and is itself at most R
// from that root. Then come the ordinary passes.
pub(crate) fn copy_hops(passes: usize, impact_reach: usize) -> u64 {
    if impact_reach == 0 {
        return passes as u64;
    }
    (impact_reach as u64)
        .saturating_mul(3)
        .saturating_add(1)
        .saturating_add(passes as u64)
}

fn hit(a: &Body, b: &Body) -> Option<(f32, [f32; 3])> {
    let relative = offset(a.disp, b.disp);
    first_touch(offset(a.motion.pos, b.motion.pos), relative, reach(a, b))
}

fn strikes(scene: Scene) -> Vec<(usize, f32)> {
    let Scene {
        bodies,
        relations,
        params,
        ..
    } = scene;
    let threshold = params.sleep.wake_speed as f32;
    let mut roots: Vec<_> = bodies
        .par_iter()
        .with_min_len(256)
        .enumerate()
        .filter_map(|(i, a)| {
            if a.immovable || a.disp == [0; 3] {
                return None;
            }
            let moving = a.disp.map(|v| v as f32);
            if dot(moving, moving) <= threshold * threshold {
                return None;
            }
            let mut time = f32::INFINITY;
            let mut pushed = false;
            for &j in relations.of(i) {
                let b = &bodies[j as usize];
                if b.immovable {
                    continue;
                }
                let relative = offset(a.disp, b.disp);
                if relative == [0.; 3] {
                    continue;
                }
                if let Some((t, n)) = hit(a, b) {
                    let closing = -dot(n, relative);
                    let normal_length = dot(n, n).sqrt();
                    let approach = dot(n, moving);
                    // A compressing load can move together much faster than
                    // adjacent bodies close on each other. Once both move above
                    // wake speed along the normal, allow smaller differences.
                    // Ignore drift below one percent to avoid splitting a
                    // single moving load into many competing strikes.
                    let moving_together = t == 0.
                        && approach.abs().min(dot(n, b.disp.map(|v| v as f32)).abs()) > threshold * normal_length;
                    let minimum = if moving_together {
                        threshold.min(dot(moving, moving).sqrt() * 0.01)
                    } else {
                        threshold
                    };
                    if closing > minimum * normal_length {
                        if approach < 0. {
                            if b.mass <= a.mass {
                                time = time.min(t);
                            }
                        } else if t == 0. {
                            pushed = true;
                        }
                    }
                }
            }
            // A wave of closing contacts starts at its rear. Making every
            // pushed body another source would split the wave into pairs.
            (time.is_finite() && !pushed).then_some((i, time))
        })
        .collect();
    roots.sort_unstable_by_key(|&(i, _)| bodies[i].key);
    roots
}

/// Return the arrival time, remaining speed and whether the next
/// contact needs a predicted impulse across a gap.
fn advance(
    scene: Scene,
    from: &Body,
    to: &Body,
    root: &Body,
    first_hit: Option<f32>,
    arrival: f32,
    speed: f32,
) -> Option<(f32, f32, bool)> {
    let threshold = scene.params.sleep.wake_speed as f32;
    let (time, n) = if let Some(limit) = first_hit {
        let (time, n) = hit(from, to)?;
        if time > limit {
            return None;
        }
        (time, n)
    } else {
        (arrival, offset(from.motion.pos, to.motion.pos))
    };
    let distance_sq = dot(n, n);
    if distance_sq == 0. {
        return None;
    }
    let v = root.disp.map(|x| x as f32);
    let along = dot(n, v);
    let drift = offset(from.disp, to.disp);
    let separating = dot(n, drift) > 0.;
    // Include the load behind the strike while it presses forward.
    if along > 0. && separating {
        return None;
    }
    let transmitted = speed * (along.abs() / (dot(v, v) * distance_sq).sqrt()).clamp(0., 1.);
    if transmitted <= threshold {
        return None;
    }
    let distance = distance_sq.sqrt();
    let gap = distance - reach(from, to);
    if first_hit.is_some() || gap <= 0. {
        return Some((time, transmitted, false));
    }
    // All later edges start within the margin. Count the time already
    // spent reaching this body before sweeping the rest of the gap.
    if separating || gap > scene.params.contact_margin as f32 {
        return None;
    }
    let travel = if along < 0. { speed / dot(v, v).sqrt() } else { 0. };
    let relative = [0, 1, 2].map(|axis| travel * v[axis] - to.disp[axis] as f32);
    if -dot(relative, n) <= threshold * distance {
        return None;
    }
    let start = [0, 1, 2].map(|axis| n[axis] + drift[axis] * time);
    let (delay, _) = first_touch(start, relative, reach(from, to))?;
    (time + delay <= 1.).then_some((time + delay, transmitted, true))
}

/// What the search for the groups works in, one entry per body or per root,
/// kept from tick to tick. Everything is set again before it is read.
#[derive(Default)]
pub(crate) struct ImpactMemory {
    owner: Vec<usize>,
    layer: Vec<usize>,
    local: Vec<usize>,
    load: Vec<f32>,
    arrival: Vec<f32>,
    across_gap: Vec<Option<usize>>,
    /// The first one per root is in use.
    groups: Vec<Vec<usize>>,
    front: Vec<usize>,
    next: Vec<usize>,
}

#[cfg(test)]
impl ImpactMemory {
    pub fn scribble(&mut self) {
        let Self { owner, layer, local, load, arrival, across_gap, groups, front, next } = self;
        [owner, layer, local, front, next].into_iter().for_each(|v| v.fill(1));
        [load, arrival].into_iter().for_each(|v| v.fill(777.0));
        across_gap.fill(Some(1));
        groups.iter_mut().for_each(|g| *g = vec![2, 1, 0]);
    }
}

pub(super) fn seed(scene: Scene, states: &mut [PassState], impact_reach: usize, memory: &mut ImpactMemory) {
    let roots = strikes(scene);
    if roots.is_empty() {
        return;
    }
    // Breadth first, in key order within each layer. All members of one
    // front precede those of the next, regardless of neighbour list order.
    let Scene { bodies, relations, .. } = scene;
    let count = bodies.len();
    let owner = filled(&mut memory.owner, count, usize::MAX);
    let layer = filled(&mut memory.layer, count, usize::MAX);
    let load = filled(&mut memory.load, count, 0.);
    let arrival = filled(&mut memory.arrival, count, 0.);
    let across_gap = filled(&mut memory.across_gap, count, None);
    if memory.groups.len() < roots.len() {
        memory.groups.resize_with(roots.len(), Vec::new);
    }
    let groups = &mut memory.groups[..roots.len()];
    groups.iter_mut().for_each(Vec::clear);
    let (front, next) = (&mut memory.front, &mut memory.next);
    front.clear();
    for (k, &(i, _)) in roots.iter().enumerate() {
        owner[i] = k;
        layer[i] = 0;
        front.push(i);
        let v = bodies[i].disp.map(|x| x as f32);
        load[i] = dot(v, v).sqrt();
    }
    for depth in 0..impact_reach {
        if front.is_empty() {
            break;
        }
        next.clear();
        for &i in front.iter() {
            let k = owner[i];
            for &j in relations.of(i) {
                let j = j as usize;
                if (owner[j] != usize::MAX && (owner[j] != k || layer[j] != depth + 1)) || bodies[j].immovable {
                    continue;
                }
                let (root, hit_time) = roots[k];
                let Some((time, transmitted, bridge)) = advance(
                    scene,
                    &bodies[i],
                    &bodies[j],
                    &bodies[root],
                    (depth == 0).then_some(hit_time),
                    arrival[i],
                    load[i],
                ) else {
                    continue;
                };
                let from = &bodies[i];
                // Compare only routes in this layer from the same root.
                // The next layer reads the earliest arrival, then the
                // strongest signal, then the predecessor with lowest key.
                if owner[j] == k {
                    let old = across_gap[j].map(|l: usize| bodies[l].key);
                    if (arrival[j], -load[j], old) <= (time, -transmitted, bridge.then_some(from.key)) {
                        continue;
                    }
                }
                arrival[j] = time;
                across_gap[j] = bridge.then_some(i);
                load[j] = transmitted;
                if owner[j] == k {
                    continue;
                }
                layer[j] = depth + 1;
                owner[j] = k;
                if groups[k].is_empty() {
                    groups[k].push(root);
                }
                groups[k].push(j);
                next.push(j);
            }
        }
        std::mem::swap(front, next);
    }
    let local = filled(&mut memory.local, count, usize::MAX);
    for (k, group) in groups.iter_mut().enumerate() {
        let (root, time) = roots[k];
        // One awake light body already solves both neighbours in light_body.
        // A sleeping one cannot do so until it knows it has been struck.
        // Require a local heavy neighbour too. The global allocation
        // shortcut in solve must never decide whether a patch qualifies.
        let needs_help = |&i: &usize| {
            let body = &bodies[i];
            let mut heavy = false;
            let mut peer = body.asleep;
            for &j in relations.of(i) {
                let j = j as usize;
                if owner[j] != k {
                    continue;
                }
                let other = &bodies[j];
                heavy |= is_light_for(body, other);
                peer |= !is_light_for(body, other) && !is_light_for(other, body);
            }
            heavy && peer
        };
        if !group.iter().any(needs_help) {
            continue;
        }
        group.sort_unstable_by_key(|&i| bodies[i].key);
        for (l, &i) in group.iter().enumerate() {
            local[i] = l;
        }
        solve_group(scene, states, group, local, across_gap, (root, time));
        for &mut i in group {
            local[i] = usize::MAX;
        }
    }
}

fn solve_group(
    scene: Scene,
    states: &mut [PassState],
    group: &[usize],
    local: &[usize],
    across_gap: &[Option<usize>],
    (root, time): (usize, f32),
) {
    let Scene {
        bodies,
        relations,
        params,
        ..
    } = scene;
    let mut contacts = Vec::new();
    let mut inverse_mass = Vec::new();
    let mut velocity = Vec::new();
    let wall = group.len();
    for (a, &i) in group.iter().enumerate() {
        let body = &bodies[i];
        inverse_mass.push(1. / f64::from(body.mass));
        velocity.push(DVec3::from_array(to_f32(body.off).map(f64::from)));
        for &j in relations.of(i) {
            let j = j as usize;
            let b = local[j];
            if b == usize::MAX || b <= a {
                continue;
            }
            let contact = if across_gap[i] == Some(j) || across_gap[j] == Some(i) {
                Some((0., offset(body.motion.pos, bodies[j].motion.pos)))
            } else {
                hit(body, &bodies[j])
            };
            if let Some((t, n)) = contact {
                let limit = if i == root || j == root { time } else { 0. };
                if t <= limit && dot(n, n) > 0. {
                    contacts.push(Contact {
                        a,
                        b,
                        normal: DVec3::from_array(n.map(f64::from)).normalize(),
                    });
                }
            }
        }
        for axis in 0..3 {
            let pos = body.motion.pos[axis];
            let normal = [DVec3::X, DVec3::Y, DVec3::Z][axis];
            if pos == body.walls.min[axis] {
                contacts.push(Contact { a, b: wall, normal });
            }
            if pos == body.walls.max[axis] {
                contacts.push(Contact {
                    a,
                    b: wall,
                    normal: -normal,
                });
            }
        }
    }
    inverse_mass.push(0.);
    velocity.push(DVec3::ZERO);
    // Bodies have key order. Give their contacts the same order
    // before doing any floating point reductions.
    contacts.sort_by_key(|c| (c.a, c.b));
    let mut solved = project(&contacts, &inverse_mass, &velocity);
    // A heavy body picking up one neighbour per tick can keep rounding
    // back to its original speed. If storing the estimate would create
    // energy, round the changed velocities towards zero instead.
    let gain: f64 = group
        .iter()
        .enumerate()
        .map(|(l, &i)| {
            let stored = solved[l].round();
            f64::from(bodies[i].mass) * (stored.length_squared() - velocity[l].length_squared())
        })
        .sum();
    // What that takes out is not dropped: `finish` adds it to the stored
    // velocity and its remainder (`PassState::kept`), so the passes of this
    // tick work with the slower whole speeds and nothing is lost over ticks.
    let mut kept = vec![DVec3::ZERO; group.len()];
    if gain > 0. {
        for (v, k) in solved.iter_mut().zip(&mut kept) {
            *k = *v - v.trunc();
            *v = v.trunc();
        }
    }
    // Advance to contact, then use the same fraction of the remaining
    // tick for everyone. A stationary neighbour can move only half the
    // margin. Shortening only its path would crush it under the striker.
    let fastest = solved.iter().map(|v| v.length()).fold(0., f64::max);
    let remaining = (1. - f64::from(time)).min(0.5 * f64::from(params.contact_margin.max(0)) / fastest.max(1.));
    for (l, &i) in group.iter().enumerate() {
        let off = to_fixed(solved[l].to_array().map(|x| x as f32));
        states[i].kept = to_fixed(kept[l].to_array().map(|x| x as f32));
        if off == states[i].off {
            continue;
        }
        let end = velocity[l] * f64::from(time) + solved[l] * remaining;
        states[i].off = off;
        states[i].end = to_fixed(end.to_array().map(|x| x as f32));
        states[i].struck = bodies[i].asleep;
        states[i].touched = true;
    }
}

/// The wall is an extra body with zero inverse mass.
struct Contact {
    a: usize,
    b: usize,
    normal: DVec3,
}
impl Contact {
    fn speed(&self, v: &[DVec3]) -> f64 {
        self.normal.dot(v[self.a] - v[self.b])
    }
}

// Minimize kinetic energy over nonnegative normal impulses. The gradient
// is relative normal speed. Conjugate directions propagate a load through
// resting contacts without waiting for the light bodies to carry it.
// Restart at the boundary of the nonnegative orthant.
fn project(contacts: &[Contact], inverse: &[f64], initial: &[DVec3]) -> Vec<DVec3> {
    let mut v = initial.to_vec();
    let mut delta = vec![DVec3::ZERO; v.len()];
    let mut impulse = vec![0.; contacts.len()];
    let mut direction = impulse.clone();
    let mut residual = impulse.clone();
    let mut previous_norm = 0.;
    for _ in 0..(contacts.len() * 3 + 4).min(128) {
        let mut norm = 0.;
        for ((c, r), &p) in contacts.iter().zip(&mut residual).zip(&impulse) {
            *r = -c.speed(&v);
            if p == 0. && *r < 0. {
                *r = 0.;
            }
            norm += *r * *r;
        }
        if norm < 1e-12 {
            break;
        }
        let beta = if previous_norm > 0. { norm / previous_norm } else { 0. };
        let mut limit = f64::INFINITY;
        let mut slope = 0.;
        delta.fill(DVec3::ZERO);
        for (((c, d), &r), &p) in contacts.iter().zip(&mut direction).zip(&residual).zip(&impulse) {
            *d = r + beta * *d;
            if *d < 0. {
                limit = limit.min(-p / *d);
            }
            slope -= c.speed(&v) * *d;
            let push = c.normal * *d;
            delta[c.a] += push * inverse[c.a];
            delta[c.b] -= push * inverse[c.b];
        }
        let curvature: f64 = contacts.iter().zip(&direction).map(|(c, d)| c.speed(&delta) * d).sum();
        if curvature <= 0. || slope <= 0. {
            previous_norm = 0.;
            continue;
        }
        let step = (slope / curvature).min(limit);
        previous_norm = if step == limit { 0. } else { norm };
        for (p, d) in impulse.iter_mut().zip(&direction) {
            *p = (*p + step * d).max(0.);
        }
        for (value, change) in v.iter_mut().zip(&delta) {
            *value += step * *change;
        }
    }
    v
}
