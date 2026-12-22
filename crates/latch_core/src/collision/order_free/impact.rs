//! Give the ordinary passes a starting impulse for a strike on a network
//! of nearby bodies. Partition by nearest strike so no body spends its
//! momentum twice. The partition lasts only for this initial estimate;
//! what the next tick's estimate needs of it is kept in each body's impact
//! record (see `record`).

use super::body::Body;
use super::fixed::{to_f32, to_fixed};
use super::fixed::{add, sub, Fixed3};
use super::light_body::is_light;
use super::record::{follows, is_calm, mass_of, seen, Mark};
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, offset};
use glam::DVec3;
use rayon::prelude::*;

// Two hops to identify strikes: one for the neighbours a body may strike
// and one more for the bodies that touch those, which decide what is left
// of a neighbour's impact record (`record::carried`). A front travels R
// hops. Each member needs the partition out to R from its root and is
// itself at most R from that root. Then come the ordinary passes.
pub(crate) fn copy_hops(passes: usize, impact_reach: usize) -> u64 {
    if impact_reach == 0 {
        return passes as u64;
    }
    (impact_reach as u64)
        .saturating_mul(3)
        .saturating_add(2)
        .saturating_add(passes as u64)
}

fn hit(a: &Body, b: &Body) -> Option<(f32, [f32; 3])> {
    hit_moving(a, b, offset(a.disp, b.disp))
}

fn hit_moving(a: &Body, b: &Body, relative: [f32; 3]) -> Option<(f32, [f32; 3])> {
    first_touch(offset(a.motion.pos, b.motion.pos), relative, reach(a, b))
}

/// How body `i` moves against body `j`. One that pushes the other and still
/// owes a change of velocity counts as if it had taken it.
fn motion_between(scene: Scene, marks: &[Mark], i: usize, j: usize) -> [f32; 3] {
    let plain = offset(scene.bodies[i].disp, scene.bodies[j].disp);
    let owed = seen(i, j, marks, scene.bodies, scene.params.contact_margin);
    if owed == [0; 3] {
        return plain;
    }
    [0, 1, 2].map(|k| plain[k] - owed[k] as f32 / 256.)
}

/// Where an estimate starts.
#[derive(Clone, Copy)]
struct Root {
    body: usize,
    /// When it first hits something, as a part of the tick.
    time: f32,
    /// It strikes something. If not, it only owes a change of velocity to
    /// the bodies that push it, and the estimate is theirs alone.
    strikes: bool,
}

fn strikes(scene: Scene, marks: &[Mark]) -> Vec<Root> {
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
            // A body that pushes one which owes leaves the search to that
            // one: its estimate must reach its pushers to be paid.
            let margin = params.contact_margin;
            let owing = |&j: &u32| marks[j as usize].owed != [0; 3] && follows(a, &bodies[j as usize], margin);
            if a.motion.record.behind != 0 && relations.of(i).iter().any(owing) {
                return None;
            }
            let mut time = f32::INFINITY;
            let mut pushed = false;
            for &j in relations.of(i) {
                let b = &bodies[j as usize];
                if b.immovable {
                    continue;
                }
                let relative = motion_between(scene, marks, i, j as usize);
                if relative == [0.; 3] {
                    continue;
                }
                if let Some((t, n)) = hit_moving(a, b, relative) {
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
                            // With a row behind it a body strikes as the row.
                            if b.mass <= a.mass.max(marks[i].load as f32) {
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
            (time.is_finite() && !pushed).then_some(Root { body: i, time, strikes: true })
        })
        .collect();
    // A body that owes starts an estimate for those that push it.
    roots.extend(marks.iter().enumerate().filter(|(_, m)| m.owed != [0; 3]).map(|(i, _)| Root { body: i, time: 0., strikes: false }));
    roots.sort_unstable_by_key(|r| (bodies[r.body].key, !r.strikes));
    roots.dedup_by_key(|r| r.body);
    // Those that owe come first in every layer of the search, so no other
    // estimate takes their pushers from them.
    roots.sort_by_key(|r| marks[r.body].owed == [0; 3]);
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

pub(super) fn seed(scene: Scene, states: &mut [PassState], marks: &mut [Mark], impact_reach: usize, lends: bool) {
    let roots = strikes(scene, marks);
    if roots.is_empty() {
        return;
    }
    // Breadth first, in key order within each layer. All members of one
    // front precede those of the next, regardless of neighbour list order.
    let Scene { bodies, relations, params, .. } = scene;
    let margin = params.contact_margin;
    let mut owner = vec![usize::MAX; bodies.len()];
    let mut groups = Vec::new();
    let mut front = Vec::new();
    let mut layer = vec![usize::MAX; bodies.len()];
    let mut load = vec![0.; bodies.len()];
    let mut arrival = vec![0.; bodies.len()];
    let mut across_gap = vec![None; bodies.len()];
    for (k, root) in roots.iter().enumerate() {
        let i = root.body;
        owner[i] = k;
        layer[i] = 0;
        groups.push(Vec::new());
        front.push(i);
        let v = bodies[i].disp.map(|x| x as f32);
        load[i] = dot(v, v).sqrt();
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
                let root = roots[k];
                // A body that pushes this one by its record belongs to the
                // load, whatever the strike would pass on to it. An
                // estimate for what is owed takes in nothing else.
                let step = if follows(&bodies[j], &bodies[i], margin) {
                    Some((arrival[i], load[i], false))
                } else if root.strikes {
                    advance(scene, &bodies[i], &bodies[j], &bodies[root.body], (depth == 0).then_some(root.time), arrival[i], load[i])
                } else {
                    None
                };
                let Some((time, transmitted, bridge)) = step else {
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
                    groups[k].push(root.body);
                }
                groups[k].push(j);
                next.push(j);
            }
        }
        front = next;
    }
    let mut local = vec![usize::MAX; bodies.len()];
    // A member's mass in the estimate: its own, and for one whose pushers
    // lie outside the group theirs as well (whole numbers, any order).
    let mut whole = vec![0u64; bodies.len()];
    for (k, mut group) in groups.into_iter().enumerate() {
        // Only a calm group counts pushers outside it and keeps records,
        // and not one whose strike goes along gravity (within 60 degrees):
        // that push is weight, which resting contacts carry, and a pile
        // with records of it slumps.
        let (way, down) = (bodies[roots[k].body].disp.map(i128::from), params.gravity.map(i128::from));
        let dot = |a: [i128; 3], b: [i128; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let weight = roots[k].strikes && 4 * dot(way, down).pow(2) > dot(way, way) * dot(down, down);
        let calm = !weight && group.iter().all(|&i| is_calm(&bodies[i], margin));
        for &i in &group {
            let outside = relations.of(i).iter().map(|&j| j as usize).filter(|&j| calm && owner[j] != k && follows(&bodies[j], &bodies[i], margin));
            whole[i] = u64::from(mass_of(&bodies[i])) + outside.map(|j| u64::from(bodies[j].motion.record.behind)).sum::<u64>();
        }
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
                let (mine, theirs) = (whole[i] as f32, whole[j] as f32);
                heavy |= is_light(mine, theirs);
                peer |= !is_light(mine, theirs) && !is_light(theirs, mine);
            }
            heavy && peer
        };
        let owes = |&i: &usize| marks[i].owed != [0; 3];
        if !group.iter().any(needs_help) && !group.iter().any(owes) {
            continue;
        }
        group.sort_unstable_by_key(|&i| bodies[i].key);
        for (l, &i) in group.iter().enumerate() {
            local[i] = l;
        }
        let estimate = Group { members: &group, local: &local, across_gap: &across_gap, whole: &whole, root: roots[k], number: k as u32 + 1, calm, lends };
        solve_group(scene, states, marks, estimate);
        for i in group {
            local[i] = usize::MAX;
        }
    }
}

/// One estimate: the bodies one root claimed.
struct Group<'a> {
    /// In key order.
    members: &'a [usize],
    /// Each member's place in `members`, by body.
    local: &'a [usize],
    across_gap: &'a [Option<usize>],
    /// Each member's mass with that of its pushers outside the group.
    whole: &'a [u64],
    root: Root,
    /// Counted from 1.
    number: u32,
    /// It may keep records: no member is faster than the margin in a tick
    /// (`record::is_calm`) and the strike is not along gravity.
    calm: bool,
    /// `ResolverConfig::impact_lends`.
    lends: bool,
}

/// The bodies that push a member from outside its estimate, as one body.
struct Outside {
    /// Their velocity, by mass, in 1/256 units.
    velocity: Fixed3,
    /// Its place among the bodies of the solve.
    at: usize,
}

fn solve_group(scene: Scene, states: &mut [PassState], marks: &mut [Mark], group: Group) {
    let Scene {
        bodies,
        relations,
        params,
        ..
    } = scene;
    let Group { members, local, across_gap, whole, root, number, calm, lends } = group;
    let margin = params.contact_margin;
    let time = root.time;
    let gap = |a: &Body, b: &Body| {
        let apart = offset(a.motion.pos, b.motion.pos);
        f64::from((dot(apart, apart).sqrt() - reach(a, b)).max(0.))
    };
    let mut contacts = Vec::new();
    let mut inverse_mass = Vec::new();
    let mut own = Vec::new();
    // After the members and the wall come the pushers outside the group:
    // one body for each member that has any, with their mass and velocity.
    let mut outside: Vec<Option<Outside>> = Vec::new();
    let mut loads: Vec<(f64, DVec3)> = Vec::new();
    let wall = members.len();
    for (a, &i) in members.iter().enumerate() {
        let body = &bodies[i];
        inverse_mass.push(1. / f64::from(body.mass));
        own.push(DVec3::from_array(to_f32(body.off).map(f64::from)));
        let extra = whole[i] - u64::from(mass_of(body));
        outside.push((extra > 0).then(|| {
            // Whole numbers, so the pushers may come in any order.
            let (mut momentum, mut from, mut room) = ([0i128; 3], [0i128; 3], f64::INFINITY);
            for &j in relations.of(i) {
                let other = &bodies[j as usize];
                if local[j as usize] != usize::MAX || !follows(other, body, margin) {
                    continue;
                }
                let weight = i128::from(other.motion.record.behind);
                for k in 0..3 {
                    momentum[k] += weight * i128::from(other.off[k]);
                    from[k] += weight * i128::from(i64::from(body.motion.pos[k]) - i64::from(other.motion.pos[k]));
                }
                room = room.min(gap(body, other));
            }
            let half = i128::from(extra) / 2;
            let velocity = momentum.map(|p| ((p + if p < 0 { -half } else { half }) / i128::from(extra)) as i64);
            let at = wall + 1 + loads.len();
            // They may come closer by the room between them and no more.
            let normal = DVec3::from_array(from.map(|v| v as f64)).normalize_or_zero();
            if normal != DVec3::ZERO {
                contacts.push(Contact { a, b: at, normal, room });
            }
            // With the change they owe already.
            loads.push((1. / extra as f64, DVec3::from_array(add(velocity, marks[i].owed).map(|v| v as f64 / 256.))));
            Outside { velocity, at }
        }));
        for &j in relations.of(i) {
            let j = j as usize;
            let b = local[j];
            if b == usize::MAX || b <= a {
                continue;
            }
            let other = &bodies[j];
            let apart = offset(body.motion.pos, other.motion.pos);
            // A body and one that pushes it may come closer by the room
            // between them: rounding leaves a few units even in a row
            // that moves as one, and that must not let the load go.
            let contact = if across_gap[i] == Some(j) || across_gap[j] == Some(i) {
                Some((0., apart, 0.))
            } else if follows(body, other, margin) || follows(other, body, margin) {
                Some((0., apart, gap(body, other)))
            } else {
                hit(body, other).map(|(t, n)| (t, n, 0.))
            };
            if let Some((t, n, room)) = contact {
                let limit = if i == root.body || j == root.body { time } else { 0. };
                if t <= limit && dot(n, n) > 0. {
                    contacts.push(Contact {
                        a,
                        b,
                        normal: DVec3::from_array(n.map(f64::from)).normalize(),
                        room,
                    });
                }
            }
        }
        for axis in 0..3 {
            let pos = body.motion.pos[axis];
            let normal = [DVec3::X, DVec3::Y, DVec3::Z][axis];
            if pos == body.walls.min[axis] {
                contacts.push(Contact { a, b: wall, normal, room: 0. });
            }
            if pos == body.walls.max[axis] {
                contacts.push(Contact {
                    a,
                    b: wall,
                    normal: -normal,
                    room: 0.,
                });
            }
        }
    }
    inverse_mass.push(0.);
    let mut velocity = own.clone();
    velocity.push(DVec3::ZERO);
    for &(inverse, start) in &loads {
        inverse_mass.push(inverse);
        velocity.push(start);
    }
    // A member whose pushers are all here is paid what it is owed: every
    // member behind it (its pushers, theirs and so on) takes the change of
    // velocity directly, and one with pushers outside the group passes it
    // on to them. If their mass is more than the pushers' records say, the
    // change is smaller by that; if it is less, the rest of the row has not
    // closed up yet and the debt waits. So nobody takes more than was owed.
    // Members are in key order, so each body's sum has one order.
    let mut paid = vec![false; members.len()];
    let mut reached = vec![false; members.len()];
    let mut stack = Vec::new();
    let mut payers = Vec::new();
    for (a, &i) in members.iter().enumerate() {
        let owed = marks[i].owed;
        if owed == [0; 3] {
            continue;
        }
        let pushers = || relations.of(i).iter().map(|&j| j as usize).filter(|&j| follows(&bodies[j], &bodies[i], margin));
        if pushers().next().is_none() || pushers().any(|j| local[j] == usize::MAX) {
            continue;
        }
        let recorded: u64 = pushers().map(|j| u64::from(marks[j].behind)).sum();
        reached.fill(false);
        payers.clear();
        stack.extend(pushers().map(|j| local[j]));
        let mut mass = 0u64;
        while let Some(l) = stack.pop() {
            if std::mem::replace(&mut reached[l], true) {
                continue;
            }
            payers.push(l);
            mass += whole[members[l]];
            let behind = relations.of(members[l]).iter().map(|&x| x as usize);
            stack.extend(behind.filter(|&x| local[x] != usize::MAX && follows(&bodies[x], &bodies[members[l]], margin)).map(|x| local[x]));
        }
        if mass < recorded {
            continue;
        }
        paid[a] = true;
        let change = DVec3::from_array(owed.map(|v| v as f64 / 256.)) * (recorded as f64 / mass as f64);
        for &l in &payers {
            velocity[l] += change;
            if let Some(out) = &outside[l] {
                velocity[out.at] += change;
            }
        }
    }
    // Bodies have key order. Give their contacts the same order
    // before doing any floating point reductions.
    contacts.sort_by(|c, d| (c.a, c.b).cmp(&(d.a, d.b)));
    let mut solved = project(&contacts, &inverse_mass, &velocity);
    // What the members get on the account of pushers outside is not theirs
    // until those have paid. Unless the configuration lends in full, count
    // only as much of the outside mass as leaves the members no more
    // kinetic energy than they had: the largest such share, to 1/4096.
    let risen = |solved: &[DVec3]| {
        let gain: f64 = members.iter().enumerate().map(|(l, &i)| f64::from(bodies[i].mass) * (solved[l].length_squared() - own[l].length_squared())).sum();
        gain > 0.
    };
    let mut share = 1.;
    if !lends && !loads.is_empty() && risen(&solved) {
        let with = |share: f64| {
            let mut inverse = inverse_mass.clone();
            for (load, &(whole, _)) in inverse[wall + 1..].iter_mut().zip(&loads) {
                *load = whole / share;
            }
            project(&contacts, &inverse, &velocity)
        };
        let (mut low, mut high) = (0., 1.);
        for _ in 0..12 {
            let middle = 0.5 * (low + high);
            if risen(&with(middle)) {
                high = middle;
            } else {
                low = middle;
            }
        }
        share = low;
        solved = if share > 0. {
            with(share)
        } else {
            let own_only: Vec<Contact> = contacts.iter().filter(|c| c.b <= wall).copied().collect();
            project(&own_only, &inverse_mass, &velocity)
        };
    }
    let exact = solved.clone();
    // A heavy body picking up one neighbour per tick can keep rounding
    // back to its original speed. If storing the estimate would create
    // energy, round the changed velocities towards zero instead.
    let gain: f64 = members
        .iter()
        .enumerate()
        .map(|(l, &i)| {
            let stored = solved[l].round();
            f64::from(bodies[i].mass) * (stored.length_squared() - own[l].length_squared())
        })
        .sum();
    // What that takes out is not dropped: `finish` adds it to the stored
    // velocity and its remainder (`PassState::kept`), so the passes of this
    // tick work with the slower whole speeds and nothing is lost over ticks.
    let mut kept = vec![DVec3::ZERO; members.len()];
    if gain > 0. {
        for (v, k) in solved.iter_mut().zip(&mut kept) {
            *k = *v - v.trunc();
            *v = v.trunc();
        }
    }
    // Advance to contact, then use the same fraction of the remaining
    // tick for everyone. A stationary neighbour can move only half the
    // margin. Shortening only its path would crush it under the striker.
    let fastest = solved[..members.len()].iter().map(|v| v.length()).fold(0., f64::max);
    let remaining = (1. - f64::from(time)).min(0.5 * f64::from(params.contact_margin.max(0)) / fastest.max(1.));
    for (l, &i) in members.iter().enumerate() {
        let mark = &mut marks[i];
        mark.group = number;
        if paid[l] {
            mark.owed = [0; 3];
        } else if let Some(out) = &outside[l] {
            // Its pushers outside the group owe what the solve took from
            // the share of them it counted (and what they owed before, if
            // that is still unpaid).
            let taken = (exact[out.at] - velocity[out.at]) * share;
            mark.owed = sub(to_fixed((velocity[out.at] + taken).to_array().map(|x| x as f32)), out.velocity);
            mark.fresh = true;
        }
        let off = to_fixed(solved[l].to_array().map(|x| x as f32));
        states[i].kept = to_fixed(kept[l].to_array().map(|x| x as f32));
        if off == states[i].off {
            continue;
        }
        let end = own[l] * f64::from(time) + solved[l] * remaining;
        states[i].off = off;
        states[i].end = to_fixed(end.to_array().map(|x| x as f32));
        states[i].struck = bodies[i].asleep;
        states[i].touched = true;
    }
    if !calm {
        // Too fast for a record: see `record::is_calm`.
        for &i in members {
            marks[i].behind = 0;
            marks[i].owed = [0; 3];
        }
        return;
    }
    if !root.strikes {
        return;
    }
    // The mass behind each member: its own (with that of its pushers
    // outside) and that of every member farther back along the strike.
    // Whole numbers; members level with each other get the same.
    let (origin, way) = (bodies[root.body].motion.pos, bodies[root.body].disp);
    let along = |i: usize| -> i64 { (0..3).map(|k| (i64::from(bodies[i].motion.pos[k]) - i64::from(origin[k])) * i64::from(way[k])).sum() };
    let mut row: Vec<(i64, usize)> = members.iter().map(|&i| (along(i), i)).collect();
    row.sort_unstable();
    let (mut behind, mut at) = (0u64, 0);
    while at < row.len() {
        let level = row[at..].iter().take_while(|e| e.0 == row[at].0).count();
        for &(_, i) in &row[at..at + level] {
            marks[i].behind = (behind + whole[i]).min(u64::from(u32::MAX)) as u32;
        }
        behind += row[at..at + level].iter().map(|&(_, i)| whole[i]).sum::<u64>();
        at += level;
    }
}

/// The wall is an extra body with zero inverse mass.
#[derive(Clone, Copy)]
struct Contact {
    a: usize,
    b: usize,
    normal: DVec3,
    /// How much closer the two may come in the tick: the gap between them
    /// where a contact is only expected.
    room: f64,
}
impl Contact {
    fn speed(&self, v: &[DVec3]) -> f64 {
        self.normal.dot(v[self.a] - v[self.b])
    }

    /// Below zero: they come closer than they may.
    fn spare(&self, v: &[DVec3]) -> f64 {
        self.speed(v) + self.room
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
            *r = -c.spare(&v);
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
            slope -= c.spare(&v) * *d;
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
