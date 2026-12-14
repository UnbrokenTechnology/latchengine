//! Give the ordinary passes a starting impulse for a strike on a network
//! of touching bodies. Partition by nearest strike so no body spends its
//! momentum twice. The partition lasts only for this initial estimate.

use super::body::Body;
use super::fixed::{to_f32, to_fixed};
use super::light_body::is_light_for;
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, offset};
use glam::DVec3;

// One hop to identify strikes. A front travels R hops. Each member
// needs the partition out to R from its root and is itself at most R
// from that root. Then come the ordinary passes.
fn radius(passes: usize) -> usize {
    passes.saturating_mul(2)
}
pub(crate) fn copy_hops(passes: usize) -> u64 {
    (radius(passes) as u64)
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
        bodies, relations, params, ..
    } = scene;
    let threshold = params.sleep.wake_speed as f32;
    let mut roots = Vec::new();
    for (i, a) in bodies.iter().enumerate() {
        if a.immovable || a.disp == [0; 3] {
            continue;
        }
        let mut time = f32::INFINITY;
        let mut pushed = false;
        for &j in relations.of(i) {
            let b = &bodies[j as usize];
            if b.immovable || b.mass > a.mass {
                continue;
            }
            let relative = offset(a.disp, b.disp);
            if dot(relative, relative) <= threshold * threshold {
                continue;
            }
            if let Some((t, n)) = hit(a, b) {
                if dot(n, relative) < -threshold * dot(n, n).sqrt() {
                    if dot(n, a.disp.map(|v| v as f32)) < 0. {
                        time = time.min(t);
                    } else if t == 0. {
                        pushed = true;
                    }
                }
            }
        }
        // A wave of closing contacts starts at its rear. Making every
        // pushed body another source would split the wave into pairs.
        if time.is_finite() && !pushed {
            roots.push((i, time));
        }
    }
    roots.sort_unstable_by_key(|&(i, _)| bodies[i].key);
    roots
}

pub(super) fn seed(scene: Scene, states: &mut [PassState], passes: usize) {
    let roots = strikes(scene);
    if roots.is_empty() {
        return;
    }
    // Breadth first, in key order within each layer. All members of one
    // front precede those of the next, regardless of neighbour list order.
    let Scene {
        bodies, relations, params, ..
    } = scene;
    let threshold = params.sleep.wake_speed as f32;
    let mut owner = vec![usize::MAX; bodies.len()];
    let mut groups = Vec::new();
    let mut front = Vec::new();
    let mut layer = vec![usize::MAX; bodies.len()];
    let mut load = vec![0.; bodies.len()];
    for (k, &(i, _)) in roots.iter().enumerate() {
        owner[i] = k;
        layer[i] = 0;
        groups.push(vec![i]);
        front.push(i);
        let v = bodies[i].disp.map(|x| x as f32);
        load[i] = dot(v, v).sqrt();
    }
    for depth in 0..radius(passes) {
        if front.is_empty() {
            break;
        }
        let mut next = Vec::new();
        for i in front {
            let k = owner[i];
            for &j in relations.of(i) {
                let j = j as usize;
                if (owner[j] != usize::MAX && (owner[j] != k || layer[j] != depth + 1)) || bodies[j].immovable {
                    continue;
                }
                let limit = if depth == 0 { roots[k].1 } else { 0. };
                if let Some((t, n)) = hit(&bodies[i], &bodies[j]) {
                    if t > limit {
                        continue;
                    }
                    let v = bodies[roots[k].0].disp.map(|x| x as f32);
                    // Project the incoming speed onto each successive contact.
                    // Keep the strongest route from the same strike. Read this
                    // maximum only when the whole layer has finished.
                    if dot(n, n) == 0. {
                        continue;
                    }
                    // Include the load behind the strike while it is
                    // pressing forward. This lets a wave carry on next tick.
                    let along = dot(n, v);
                    if along > 0. && dot(n, offset(bodies[i].disp, bodies[j].disp)) > 0. {
                        continue;
                    }
                    let transmitted = load[i] * (along.abs() / (dot(v, v) * dot(n, n)).sqrt()).clamp(0., 1.);
                    if transmitted <= threshold {
                        continue;
                    }

                    if owner[j] == k {
                        load[j] = load[j].max(transmitted);
                        continue;
                    }
                    layer[j] = depth + 1;
                    load[j] = transmitted;
                    owner[j] = k;
                    groups[k].push(j);
                    next.push(j);
                }
            }
        }
        front = next;
    }
    let mut local = vec![usize::MAX; bodies.len()];
    for (k, mut group) in groups.into_iter().enumerate() {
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
        solve_group(scene, states, &group, &local, (root, time));
        for i in group {
            local[i] = usize::MAX;
        }
    }
}

fn solve_group(scene: Scene, states: &mut [PassState], group: &[usize], local: &[usize], (root, time): (usize, f32)) {
    let Scene {
        bodies, relations, params, ..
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
            if let Some((t, n)) = hit(body, &bodies[j]) {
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
    let solved = project(&contacts, &inverse_mass, &velocity);
    // Advance to contact, then use the same fraction of the remaining
    // tick for everyone. A stationary neighbour can move only half the
    // margin. Shortening only its path would crush it under the striker.
    let fastest = solved.iter().map(|v| v.length()).fold(0., f64::max);
    let remaining = (1. - f64::from(time)).min(0.5 * f64::from(params.contact_margin.max(0)) / fastest.max(1.));
    for (l, &i) in group.iter().enumerate() {
        let off = to_fixed(solved[l].to_array().map(|x| x as f32));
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
