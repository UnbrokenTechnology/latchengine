//! Give the ordinary passes a starting impulse for a strike on a network
//! of nearby bodies. Partition by nearest strike so no body spends its
//! momentum twice. The partition lasts only for this initial estimate.

use super::body::Body;
use crate::fine::{along as fine_along, fine, length as fine_length, product, quotient, to_fixed, Fine3, FINE, FINE_BITS};
use super::light_body::is_light_for;
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::sweep_toi::first_touch;
use crate::fixed::{
    add, along, dot, from_units, length, offset, part, ratio, round_shift, round_shift_wide, scale, sub, unit, Fixed3, LENGTH_BITS, ONE, UNIT,
    UNIT_BITS,
};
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

fn hit(a: &Body, b: &Body) -> Option<(i64, Fixed3)> {
    let relative = offset(a.disp, b.disp);
    first_touch(offset(a.motion.pos, b.motion.pos), relative, reach(a, b))
}

fn strikes(scene: Scene) -> Vec<(usize, i64)> {
    let Scene {
        bodies,
        relations,
        params,
        ..
    } = scene;
    let threshold = i64::from(params.sleep.wake_speed) * ONE;
    let mut roots: Vec<_> = bodies
        .par_iter()
        .with_min_len(256)
        .enumerate()
        .filter_map(|(i, a)| {
            if a.immovable || a.disp == [0; 3] {
                return None;
            }
            let moving = from_units(a.disp);
            if dot(moving, moving) <= threshold * threshold {
                return None;
            }
            let mut time = None;
            let mut pushed = false;
            for &j in relations.of(i) {
                let b = &bodies[j as usize];
                if b.immovable {
                    continue;
                }
                let relative = offset(a.disp, b.disp);
                if relative == [0; 3] {
                    continue;
                }
                if let Some((t, n)) = hit(a, b).and_then(|(t, at)| Some((t, unit(at)?))) {
                    let closing = -along(relative, n);
                    let approach = along(moving, n);
                    // A compressing load can move together much faster than
                    // adjacent bodies close on each other. Once both move above
                    // wake speed along the normal, allow smaller differences.
                    // Ignore drift below one percent to avoid splitting a
                    // single moving load into many competing strikes.
                    let moving_together = t == 0 && approach.abs().min(along(from_units(b.disp), n).abs()) > threshold;
                    let minimum = if moving_together {
                        threshold.min(length(moving) / 100)
                    } else {
                        threshold
                    };
                    if closing > minimum {
                        if approach < 0 {
                            if b.mass <= a.mass {
                                time = Some(time.map_or(t, |earliest: i64| earliest.min(t)));
                            }
                        } else if t == 0 {
                            pushed = true;
                        }
                    }
                }
            }
            // A wave of closing contacts starts at its rear. Making every
            // pushed body another source would split the wave into pairs.
            time.filter(|_| !pushed).map(|time| (i, time))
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
    first_hit: Option<i64>,
    arrival: i64,
    speed: i64,
) -> Option<(i64, i64, bool)> {
    let threshold = i64::from(scene.params.sleep.wake_speed) * ONE;
    let (time, n) = if let Some(limit) = first_hit {
        let (time, n) = hit(from, to)?;
        if time > limit {
            return None;
        }
        (time, n)
    } else {
        (arrival, offset(from.motion.pos, to.motion.pos))
    };
    let normal = unit(n)?;
    let v = from_units(root.disp);
    let ahead = along(v, normal);
    let drift = offset(from.disp, to.disp);
    let separating = dot(n, drift) > 0;
    // Include the load behind the strike while it presses forward.
    if ahead > 0 && separating {
        return None;
    }
    let transmitted = part(speed, ratio(ahead.abs(), length(v).max(1)));
    if transmitted <= threshold {
        return None;
    }
    let gap = length(n) - reach(from, to);
    if first_hit.is_some() || gap <= 0 {
        return Some((time, transmitted, false));
    }
    // All later edges start within the margin. Count the time already
    // spent reaching this body before sweeping the rest of the gap.
    if separating || gap > i64::from(scene.params.contact_margin) * ONE {
        return None;
    }
    let travel = if ahead < 0 { ratio(speed, length(v).max(1)) } else { 0 };
    let relative = sub(scale(v, travel), from_units(to.disp));
    if -along(relative, normal) <= threshold {
        return None;
    }
    let start = add(n, scale(drift, time));
    let (delay, _) = first_touch(start, relative, reach(from, to))?;
    (time + delay <= UNIT).then_some((time + delay, transmitted, true))
}

pub(super) fn seed(scene: Scene, states: &mut [PassState], impact_reach: usize) {
    let roots = strikes(scene);
    if roots.is_empty() {
        return;
    }
    // Breadth first, in key order within each layer. All members of one
    // front precede those of the next, regardless of neighbour list order.
    let Scene { bodies, relations, .. } = scene;
    let mut owner = vec![usize::MAX; bodies.len()];
    let mut groups = Vec::new();
    let mut front = Vec::new();
    let mut layer = vec![usize::MAX; bodies.len()];
    let mut load = vec![0; bodies.len()];
    let mut arrival = vec![0; bodies.len()];
    let mut across_gap = vec![None; bodies.len()];
    for (k, &(i, _)) in roots.iter().enumerate() {
        owner[i] = k;
        layer[i] = 0;
        groups.push(Vec::new());
        front.push(i);
        load[i] = length(from_units(bodies[i].disp));
    }
    for depth in 0..impact_reach {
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
        front = next;
    }
    let mut local = vec![usize::MAX; bodies.len()];
    for group in &mut groups {
        group.sort_unstable_by_key(|&i| bodies[i].key);
        for (l, &i) in group.iter().enumerate() {
            local[i] = l;
        }
    }
    // No body is in two groups, so they can be solved at the same time.
    let solve = |(k, group): (usize, &Vec<usize>)| {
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
        let near = |j: usize| (owner[j] == k).then(|| local[j]);
        if group.iter().any(needs_help) { solve_group(scene, group, near, &across_gap, roots[k]) } else { Vec::new() }
    };
    let solved: Vec<Vec<Estimate>> = groups.par_iter().enumerate().map(solve).collect();
    for Estimate { body, off, end } in solved.into_iter().flatten() {
        let state = &mut states[body];
        if off != state.off {
            state.off = off;
            state.end = end;
            state.struck = bodies[body].asleep;
            state.touched = true;
        }
    }
}

/// How a struck body moves this tick, before the passes.
struct Estimate {
    body: usize,
    off: Fixed3,
    end: Fixed3,
}

/// `near`: where in `group` a body is, if it is in it.
fn solve_group(
    scene: Scene,
    group: &[usize],
    near: impl Fn(usize) -> Option<usize>,
    across_gap: &[Option<usize>],
    (root, time): (usize, i64),
) -> Vec<Estimate> {
    let Scene {
        bodies,
        relations,
        params,
        ..
    } = scene;
    let mut contacts = Vec::new();
    let lightest = group.iter().map(|&i| bodies[i].mass).min().unwrap_or(1);
    let mut inverse_mass = Vec::new();
    let mut velocity = Vec::new();
    let wall = group.len();
    for (a, &i) in group.iter().enumerate() {
        let body = &bodies[i];
        inverse_mass.push(((i128::from(lightest) << INVERSE_BITS) / i128::from(body.mass)) as i64);
        velocity.push(fine(body.off));
        for &j in relations.of(i) {
            let j = j as usize;
            let Some(b) = near(j).filter(|&b| b > a) else {
                continue;
            };
            let contact = if across_gap[i] == Some(j) || across_gap[j] == Some(i) {
                Some((0, offset(body.motion.pos, bodies[j].motion.pos)))
            } else {
                hit(body, &bodies[j])
            };
            if let Some((t, n)) = contact {
                let limit = if i == root || j == root { time } else { 0 };
                if let Some(normal) = unit(n).filter(|_| t <= limit) {
                    contacts.push(Contact { a, b, normal });
                }
            }
        }
        for axis in 0..3 {
            let pos = body.motion.pos[axis];
            let toward = |sign: i64| [0, 1, 2].map(|k| if k == axis { sign * UNIT } else { 0 });
            if pos == body.walls.min[axis] {
                contacts.push(Contact { a, b: wall, normal: toward(1) });
            }
            if pos == body.walls.max[axis] {
                contacts.push(Contact {
                    a,
                    b: wall,
                    normal: toward(-1),
                });
            }
        }
    }
    inverse_mass.push(0);
    velocity.push([0; 3]);
    let mut solved = project(&contacts, &inverse_mass, &velocity);
    // A heavy body picking up one neighbour per tick can keep rounding
    // back to its original speed. If storing the estimate would create
    // energy, round the changed velocities towards zero instead.
    let energy = |i: usize, v: Fixed3| i128::from(bodies[i].mass) * i128::from(dot(v, v));
    let gain: i128 = group
        .iter()
        .zip(&solved)
        .map(|(&i, v)| energy(i, v.map(|c| round_shift(c, FINE_BITS) * ONE)) - energy(i, bodies[i].off))
        .sum();
    if gain > 0 {
        for v in &mut solved {
            *v = v.map(|c| c / FINE * FINE);
        }
    }
    // Advance to contact, then use the same fraction of the remaining
    // tick for everyone. A stationary neighbour can move only half the
    // margin. Shortening only its path would crush it under the striker.
    let fastest = solved.iter().map(|&v| fine_length(v)).max().unwrap_or(0).max(FINE);
    let half_margin = i64::from(params.contact_margin.max(0)) * (FINE / 2);
    let remaining = (UNIT - time).min(ratio(half_margin, fastest));
    let estimate = |(l, &body): (usize, &usize)| {
        let end = [0, 1, 2].map(|k| {
            let path = i128::from(velocity[l][k]) * i128::from(time) + i128::from(solved[l][k]) * i128::from(remaining);
            round_shift_wide(path, UNIT_BITS + FINE_BITS - LENGTH_BITS)
        });
        Estimate { body, off: to_fixed(solved[l]), end }
    };
    group.iter().enumerate().map(estimate).collect()
}

/// The wall is an extra body with zero inverse mass.
struct Contact {
    a: usize,
    b: usize,
    normal: Fixed3,
}

/// Fractional bits of an inverse mass, counted in that of the group's
/// lightest body.
const INVERSE_BITS: u32 = 50;
/// Fractional bits of a change of speed: the heaviest body's is tiny.
const CHANGE_BITS: u32 = 48;
/// Fractional bits of the step along a direction.
const STEP_BITS: u32 = 40;
/// Bits of a direction's largest part. With very unequal masses directions
/// can grow from step to step; longer ones are scaled down before use.
const DIRECTION_BITS: u32 = 48;
/// A direction with more bits than this starts again from the gradient.
const MOST_DIRECTION_BITS: u32 = 90;

/// Squared speed, in 2^48ths, of an error too small to matter: 1/65,536 of a
/// unit per tick.
const SETTLED: i128 = 1 << 16;

// Minimize kinetic energy over nonnegative normal impulses. The gradient
// is relative normal speed. Conjugate directions propagate a load through
// resting contacts without waiting for the light bodies to carry it.
// Restart at the boundary of the nonnegative orthant.
//
// Speeds and impulses are in 2^24ths of a unit (times the lightest mass).
// Every sum is of whole numbers, so the order of the contacts does not matter.
fn project(contacts: &[Contact], inverse: &[i64], initial: &[Fine3]) -> Vec<Fine3> {
    let mut v = initial.to_vec();
    let mut delta = vec![[0i128; 3]; v.len()];
    let mut impulse = vec![0i128; contacts.len()];
    let mut direction = impulse.clone();
    let mut residual = impulse.clone();
    let mut previous_norm = 0;
    for _ in 0..(contacts.len() * 3 + 4).min(128) {
        let mut norm = 0;
        for ((c, r), &p) in contacts.iter().zip(&mut residual).zip(&impulse) {
            *r = -i128::from(fine_along(c.normal, sub(v[c.a], v[c.b])));
            if p == 0 && *r < 0 {
                *r = 0;
            }
            norm += *r * *r;
        }
        if norm < SETTLED {
            break;
        }
        let beta = if previous_norm > 0 { quotient(norm, previous_norm, UNIT_BITS) } else { 0 };
        let mut limit = i128::MAX;
        let mut slope = 0;
        delta.fill([0; 3]);
        for (d, &r) in direction.iter_mut().zip(&residual) {
            *d = r.saturating_add(product(beta, *d, UNIT_BITS));
        }
        let bits_of = |direction: &[i128]| 128 - direction.iter().fold(0, |all, d| all | d.unsigned_abs()).leading_zeros();
        let mut bits = bits_of(&direction);
        if bits > MOST_DIRECTION_BITS {
            direction.copy_from_slice(&residual);
            bits = bits_of(&direction);
        }
        let scale = bits.saturating_sub(DIRECTION_BITS);
        for ((c, d), &p) in contacts.iter().zip(&direction).zip(&impulse) {
            let d = d >> scale;
            if d < 0 {
                // Rounded up, so that what limits the step ends at zero.
                limit = limit.min(quotient(p, -d, STEP_BITS) + 1);
            }
            slope -= i128::from(fine_along(c.normal, sub(v[c.a], v[c.b]))) * d;
            for (body, sign) in [(c.a, 1), (c.b, -1)] {
                let push = (d * i128::from(sign * inverse[body])) >> (INVERSE_BITS + FINE_BITS - CHANGE_BITS);
                for k in 0..3 {
                    delta[body][k] += (push * i128::from(c.normal[k])) >> UNIT_BITS;
                }
            }
        }
        let curvature: i128 = contacts
            .iter()
            .zip(&direction)
            .map(|(c, d)| {
                let apart = [0, 1, 2].map(|k| delta[c.a][k] - delta[c.b][k]);
                let speed: i128 = (0..3).map(|k| apart[k] * i128::from(c.normal[k])).sum();
                (speed >> UNIT_BITS) * (d >> scale)
            })
            .sum();
        if curvature <= 0 || slope <= 0 {
            previous_norm = 0;
            continue;
        }
        let step = quotient(slope, curvature, STEP_BITS + CHANGE_BITS - FINE_BITS).min(limit);
        previous_norm = if step == limit { 0 } else { norm };
        for (p, d) in impulse.iter_mut().zip(&direction) {
            *p = (*p + product(step, d >> scale, STEP_BITS)).max(0);
        }
        for (value, change) in v.iter_mut().zip(&delta) {
            for k in 0..3 {
                value[k] += round_shift_wide(step * change[k], STEP_BITS + CHANGE_BITS - FINE_BITS);
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any masses, at the highest speeds, in rows and in rings: the numbers
    /// fit (tests check for overflow), momentum stays, and energy does not
    /// rise.
    #[test]
    fn any_mix_of_masses_fits() {
        let mut state = 5u64;
        let mut next = |bound: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (state >> 33) % bound
        };
        for _ in 0..3_000 {
            let count = 2 + next(24) as usize;
            let masses: Vec<i128> = (0..count).map(|_| (1i128 << next(32)) + next(1_000) as i128).collect();
            let lightest = *masses.iter().min().unwrap();
            let inverse: Vec<i64> = masses.iter().map(|m| ((lightest << INVERSE_BITS) / m) as i64).collect();
            let speed = [1, 300, 32_768][next(3) as usize];
            let velocity: Vec<Fine3> = (0..count).map(|_| [0; 3].map(|_: i64| (next(2 * speed + 1) as i64 - speed as i64) * FINE)).collect();
            let mut contacts = Vec::new();
            for a in 0..count {
                for b in a + 1..count {
                    if b == a + 1 || next(6) == 0 {
                        let n = [0; 3].map(|_: i64| next(2_001) as i64 - 1_000);
                        contacts.extend(unit(n).map(|normal| Contact { a, b, normal }));
                    }
                }
            }
            let solved = project(&contacts, &inverse, &velocity);
            // Compared in floating point, as a check from outside.
            let sums = |v: &[Fine3]| {
                let of = |k: usize| v.iter().zip(&masses).map(|(v, &m)| m as f64 * v[k] as f64 / FINE as f64).sum::<f64>();
                let energy = v.iter().zip(&masses).map(|(v, &m)| m as f64 * v.iter().map(|&c| (c as f64 / FINE as f64).powi(2)).sum::<f64>()).sum::<f64>();
                ([of(0), of(1), of(2)], energy)
            };
            let ((p0, e0), (p1, e1)) = (sums(&velocity), sums(&solved));
            let most = masses.iter().sum::<i128>() as f64 * speed as f64;
            for k in 0..3 {
                assert!((p0[k] - p1[k]).abs() < 1e-5 * most, "momentum {p0:?} became {p1:?}: {masses:?}");
            }
            assert!(e1 <= e0 * (1.0 + 1e-6) + 1e-3 * most, "energy {e0} became {e1}: {masses:?}");
        }
    }
}
