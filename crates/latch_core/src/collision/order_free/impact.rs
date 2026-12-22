//! Give the ordinary passes a starting impulse for a strike on a network
//! of nearby bodies. Partition by nearest strike so no body spends its
//! momentum twice. The partition lasts only for this initial estimate;
//! what the next tick's estimate needs of it is kept in each body's impact
//! record (see `record`).

use super::body::Body;
use super::light_body::is_light;
use super::memory::filled;
use super::record::{follows, is_calm, mass_of, pushed_by, seen, Mark, HELD_TICKS};
use super::relations::reach;
use super::solver::{PassState, Scene};
use crate::collision::sweep_toi::first_touch;
use crate::fine::{along as fine_along, direction, fine, length as fine_length, product, quotient, to_fixed, wide_dot, Fine3, FINE, FINE_BITS};
use crate::fixed::{
    add, along, dot, from_units, length, offset, part, ratio, round_shift_wide, scale, sub, unit, Fixed3, LENGTH_BITS, ONE, UNIT, UNIT_BITS,
};
use rayon::prelude::*;

// Three hops to identify strikes: one for the neighbours a body may strike,
// one more for the bodies that touch those, which decide what is left of
// a neighbour's impact record (`record::carried`), and a third for what
// those have ahead of them (`record::pushed_by`). A front travels R
// hops. Each member needs the partition out to R from its root and is
// itself at most R from that root. Then come the ordinary passes.
pub(crate) fn copy_hops(passes: usize, impact_reach: usize) -> u64 {
    if impact_reach == 0 {
        return passes as u64;
    }
    (impact_reach as u64)
        .saturating_mul(3)
        .saturating_add(3)
        .saturating_add(passes as u64)
}

fn hit(a: &Body, b: &Body) -> Option<(i64, Fixed3)> {
    hit_moving(a, b, offset(a.disp, b.disp))
}

fn hit_moving(a: &Body, b: &Body, relative: Fixed3) -> Option<(i64, Fixed3)> {
    first_touch(offset(a.motion.pos, b.motion.pos), relative, reach(a, b))
}

/// How body `i` moves against body `j`. One that the other holds a push for
/// counts as if it had received its part (`record::seen`).
fn motion_between(scene: Scene, marks: &[Mark], i: usize, j: usize) -> Fixed3 {
    let plain = offset(scene.bodies[i].disp, scene.bodies[j].disp);
    sub(plain, seen(i, j, marks, scene.bodies, scene.params.contact_margin))
}

/// Bodies of a row that moves as one differ by a unit or two of velocity
/// from rounding. Above 100 units a tick that counts as a strike already.
const IDLE: i64 = 5 * ONE / 2;

/// Where an estimate starts.
#[derive(Clone, Copy)]
struct Root {
    body: usize,
    /// When it first hits something, as a part of the tick.
    time: i64,
    /// It strikes something. If not, it only holds a push, and the estimate
    /// is for the bodies ahead of it alone.
    strikes: bool,
    /// It closes on a body by more than whole-unit rounding leaves between
    /// the bodies of a row that moves as one (`IDLE` units a tick): the
    /// front of a push or a real hit.
    meets: bool,
}

fn strikes(scene: Scene, marks: &[Mark]) -> Vec<Root> {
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
            let mut meets = false;
            for &j in relations.of(i) {
                let b = &bodies[j as usize];
                if b.immovable {
                    continue;
                }
                let relative = motion_between(scene, marks, i, j as usize);
                if relative == [0; 3] {
                    continue;
                }
                if let Some((t, n)) = hit_moving(a, b, relative).and_then(|(t, at)| Some((t, unit(at)?))) {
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
                            // With a row behind it a body strikes as the row.
                            if b.mass <= a.mass.max(i64::from(marks[i].load)) {
                                time = Some(time.map_or(t, |earliest: i64| earliest.min(t)));
                                meets |= closing > IDLE;
                            }
                        } else if t == 0 {
                            pushed = true;
                        }
                    }
                }
            }
            // A wave of closing contacts starts at its rear. Making every
            // pushed body another source would split the wave into pairs.
            time.filter(|_| !pushed).map(|time| Root { body: i, time, strikes: true, meets })
        })
        .collect();
    // A body that holds momentum starts an estimate for those it pushes.
    let waits = |m: &Mark| m.held != [0; 3];
    roots.extend(marks.iter().enumerate().filter(|(_, m)| waits(m)).map(|(i, _)| Root { body: i, time: 0, strikes: false, meets: false }));
    roots.sort_unstable_by_key(|r| (bodies[r.body].key, !r.strikes));
    roots.dedup_by_key(|r| r.body);
    // Those come first in every layer of the search, so no other estimate
    // takes the bodies they need from them.
    roots.sort_by_key(|r| !waits(&marks[r.body]));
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

/// What the search for the groups works in, one entry per body or per root,
/// kept from tick to tick. Everything is set again before it is read. (The
/// groups themselves are solved at the same time, each in memory of its own.)
#[derive(Default)]
pub(crate) struct ImpactMemory {
    owner: Vec<usize>,
    layer: Vec<usize>,
    local: Vec<usize>,
    load: Vec<i64>,
    arrival: Vec<i64>,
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
        [load, arrival].into_iter().for_each(|v| v.fill(777));
        across_gap.fill(Some(1));
        groups.iter_mut().for_each(|g| *g = vec![2, 1, 0]);
    }
}

/// `records`: `ResolverConfig::impact_holds`. Without it no estimate keeps
/// an impact record, so none is ever read either.
pub(super) fn seed(scene: Scene, states: &mut [PassState], marks: &mut [Mark], impact_reach: usize, records: bool, memory: &mut ImpactMemory) {
    let roots = strikes(scene, marks);
    if roots.is_empty() {
        return;
    }
    // Breadth first, in key order within each layer. All members of one
    // front precede those of the next, regardless of neighbour list order.
    let Scene { bodies, relations, params, .. } = scene;
    let margin = params.contact_margin;
    let count = bodies.len();
    let owner = filled(&mut memory.owner, count, usize::MAX);
    let layer = filled(&mut memory.layer, count, usize::MAX);
    let load = filled(&mut memory.load, count, 0);
    let arrival = filled(&mut memory.arrival, count, 0);
    let across_gap = filled(&mut memory.across_gap, count, None);
    if memory.groups.len() < roots.len() {
        memory.groups.resize_with(roots.len(), Vec::new);
    }
    let groups = &mut memory.groups[..roots.len()];
    groups.iter_mut().for_each(Vec::clear);
    let (front, next) = (&mut memory.front, &mut memory.next);
    // With impact records there are three searches, each over the
    // bodies the one before left. First the strikes that are more than
    // rounding (`Root::meets`): they take in what is held near them, so one
    // estimate holds real bodies of both speeds and puts what it gives up
    // at its far edge. Then what is still held, for the bodies ahead of
    // it. Last the strikes of a unit or two, of which a row that moves as
    // one has many: they would cut that row into pieces. Without records
    // all search together.
    let class = |r: &Root| match (records, r.strikes, r.meets) {
        (false, ..) | (true, true, true) => 0,
        (true, false, _) => 1,
        (true, true, false) => 2,
    };
    let rounds = if records { 3 } else { 1 };
    for round in 0..rounds {
        front.clear();
        for (k, root) in roots.iter().enumerate() {
            let i = root.body;
            if class(root) != round || owner[i] != usize::MAX {
                continue;
            }
            owner[i] = k;
            layer[i] = 0;
            front.push(i);
            load[i] = length(from_units(bodies[i].disp));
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
                    // A strike leaves what is held at the end of its reach to
                    // an estimate of its own: here it could not be handed on.
                    if rounds > 1 && round == 0 && depth + 1 == impact_reach && marks[j].held != [0; 3] {
                        continue;
                    }
                    let root = roots[k];
                    // An estimate for what is held takes in only the bodies
                    // ahead: those its root pushes, and what they push.
                    // With nobody ahead any more, it takes in the bodies around
                    // that are awake.
                    // A body that pushes this one by its record belongs to the
                    // load of a strike, whatever the strike would pass on to it.
                    let step = if !root.strikes {
                        let takes = if marks[root.body].front == 0 { !bodies[j].asleep } else { follows(&bodies[i], &bodies[j], margin) };
                        takes.then_some((arrival[i], load[i], false))
                    } else if follows(&bodies[j], &bodies[i], margin) {
                        Some((arrival[i], load[i], false))
                    } else {
                        advance(scene, &bodies[i], &bodies[j], &bodies[root.body], (depth == 0).then_some(root.time), arrival[i], load[i])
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
            std::mem::swap(front, next);
        }
    }
    let local = filled(&mut memory.local, count, usize::MAX);
    for group in groups.iter_mut() {
        group.sort_unstable_by_key(|&i| bodies[i].key);
        for (l, &i) in group.iter().enumerate() {
            local[i] = l;
        }
    }
    // No body is in two groups, and an estimate reads no other estimate's
    // results, so they can be solved at the same time.
    let marks_before = &*marks;
    let (owner, local, across_gap) = (&*owner, &*local, &*across_gap);
    let solve = |(k, group): (usize, &Vec<usize>)| {
        // Only a calm group counts pushers outside it and keeps records,
        // and not one whose strike goes along gravity (within 60 degrees):
        // that push is weight, which resting contacts carry, and a pile
        // with records of it slumps.
        let root = roots[k];
        let (way, down) = (bodies[root.body].disp.map(i64::from), params.gravity.map(i64::from));
        let weight = root.strikes && 4 * wide_dot(way, down).pow(2) > wide_dot(way, way) * wide_dot(down, down);
        let calm = !weight && group.iter().all(|&i| is_calm(&bodies[i], margin));
        // A member's mass for its record: its own, and for one whose pushers
        // lie outside the group theirs as well (whole numbers, any order).
        let whole: Vec<u64> = group
            .iter()
            .map(|&i| {
                let outside = relations.of(i).iter().map(|&j| j as usize).filter(|&j| calm && owner[j] != k && follows(&bodies[j], &bodies[i], margin));
                u64::from(mass_of(&bodies[i])) + outside.map(|j| u64::from(bodies[j].motion.record.behind)).sum::<u64>()
            })
            .collect();
        // One awake light body already solves both neighbours in light_body.
        // A sleeping one cannot do so until it knows it has been struck.
        // Require a local heavy neighbour too. The global allocation
        // shortcut in solve must never decide whether a patch qualifies.
        let needs_help = |(l, &i): (usize, &usize)| {
            let body = &bodies[i];
            let mut heavy = false;
            let mut peer = body.asleep;
            for &j in relations.of(i) {
                let j = j as usize;
                if owner[j] != k {
                    continue;
                }
                let (mine, theirs) = (whole[l] as i64, whole[local[j]] as i64);
                heavy |= is_light(mine, theirs);
                peer |= !is_light(mine, theirs) && !is_light(theirs, mine);
            }
            heavy && peer
        };
        let owes = |&i: &usize| marks_before[i].held != [0; 3];
        if !group.iter().enumerate().any(needs_help) && !group.iter().any(owes) {
            return Vec::new();
        }
        let near = |j: usize| (owner[j] == k).then(|| local[j]);
        let estimate = Group { members: group, across_gap, whole: &whole, root, number: k as u32 + 1, records: records && calm, attempt: Attempt::Whole };
        // An estimate that would leave its bodies and what they hold with
        // more energy than they had changes nothing. It is done again with
        // nothing given up for the bodies ahead and only as much handed on
        // as the energy that came with it pays for, and if that fails too,
        // with nothing handed on at all.
        solve_group(scene, marks_before, near, estimate)
            .or_else(|(have, need)| {
                let part = Group { attempt: Attempt::Part(have * 63, need.max(1) * 64), ..estimate };
                if have == 0 { Err((have, need)) } else { solve_group(scene, marks_before, near, part) }
            })
            .or_else(|_| solve_group(scene, marks_before, near, Group { attempt: Attempt::Plain, ..estimate }))
            .unwrap_or_default()
    };
    let solved: Vec<Vec<Estimate>> = groups.par_iter().enumerate().map(solve).collect();
    for Estimate { body, off, end, mark } in solved.into_iter().flatten() {
        marks[body] = mark;
        let state = &mut states[body];
        if off != state.off {
            state.off = off;
            state.end = end;
            state.struck = bodies[body].asleep;
            state.touched = true;
        }
    }
}

/// How a member of an estimate moves this tick, before the passes, and its
/// record.
struct Estimate {
    body: usize,
    off: Fixed3,
    end: Fixed3,
    mark: Mark,
}

/// One estimate: the bodies one root claimed.
#[derive(Clone, Copy)]
struct Group<'a> {
    /// In key order.
    members: &'a [usize],
    across_gap: &'a [Option<usize>],
    /// Each member's mass, by place in `members`, with that of its pushers outside the group.
    whole: &'a [u64],
    root: Root,
    /// Counted from 1.
    number: u32,
    /// It keeps records and holds a push: `ResolverConfig::impact_holds`,
    /// no member is faster than the margin in a tick (`record::is_calm`)
    /// and the strike is not along gravity.
    records: bool,
    attempt: Attempt,
}

/// How much an estimate does with a push that is held.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
    /// Hands on what its members hold and holds what they give up for the
    /// bodies ahead.
    Whole,
    /// Hands on this share (two numbers: of, in) and holds nothing new.
    Part(u128, u128),
    /// Neither. What its members hold stays, with half the energy it may
    /// give: a push that can never be handed on ends (`record::carried`).
    Plain,
}

/// The bodies a member pushes from inside its estimate to outside it, as
/// one body.
#[derive(Clone, Copy)]
struct Ahead {
    /// Their mass and that of the bodies they push, by their records.
    mass: u64,
    /// Its place among the bodies of the solve, if they are apart.
    at: Option<usize>,
}

/// Bits of a share of the mass ahead ([`Load`]): it is found to 1/4096.
const SHARE_BITS: u32 = 12;

/// The bodies ahead of a member as one body of the solve.
struct Load {
    mass: i128,
    velocity: Fine3,
}

/// `near`: where in the group a body is, if it is in it. Fails if it would
/// end with more energy in the bodies and in what they hold than there was:
/// by the energy that came with what was held, and the energy the members
/// would gain.
fn solve_group(scene: Scene, marks: &[Mark], near: impl Fn(usize) -> Option<usize>, group: Group) -> Result<Vec<Estimate>, (u128, u128)> {
    let Scene {
        bodies,
        relations,
        params,
        ..
    } = scene;
    let Group { members, across_gap, whole, root, number, records: holds, attempt } = group;
    let active = holds && attempt != Attempt::Plain;
    let margin = params.contact_margin;
    let time = root.time;
    let gap = |a: &Body, b: &Body| {
        (length(offset(a.motion.pos, b.motion.pos)) - reach(a, b)).max(0) << (FINE_BITS - LENGTH_BITS)
    };
    let mut contacts = Vec::new();
    let mut own: Vec<Fine3> = Vec::new();
    // After the members and the wall come the bodies ahead of the group:
    // one body for each member that pushes any, with their mass and velocity.
    let mut loads: Vec<Load> = Vec::new();
    let mut ahead: Vec<Ahead> = Vec::new();
    let wall = members.len();
    for (a, &i) in members.iter().enumerate() {
        let body = &bodies[i];
        own.push(fine(body.off));
        // The bodies it pushes that are outside the group: one extra body
        // ahead of it, with their recorded mass and their velocity by mass
        // (whole numbers, so they may come in any order).
        let mut front = Ahead { mass: 0, at: None };
        if holds {
            let (mut momentum, mut from, mut room) = ([0i128; 3], [0i128; 3], i64::MAX);
            for &j in relations.of(i) {
                let other = &bodies[j as usize];
                if near(j as usize).is_some() || !follows(body, other, margin) {
                    continue;
                }
                let weight = pushed_by(j as usize, scene);
                front.mass += weight;
                for k in 0..3 {
                    momentum[k] += i128::from(weight) * i128::from(other.off[k]);
                    from[k] += i128::from(weight) * i128::from(i64::from(body.motion.pos[k]) - i64::from(other.motion.pos[k]));
                }
                room = room.min(gap(body, other));
            }
            if attempt == Attempt::Whole && front.mass > 0 && from != [0; 3] {
                // Shortened until it fits; only its direction counts.
                let bits = 128 - from.iter().fold(0, |all, v| all | v.unsigned_abs()).leading_zeros();
                let short = bits.saturating_sub(60);
                let normal = direction(from.map(|v| if short > 0 { round_shift_wide(v, short) } else { v as i64 }));
                let half = i128::from(front.mass) / 2;
                let velocity = momentum.map(|p| ((p + if p < 0 { -half } else { half }) / i128::from(front.mass)) as i64);
                front.at = Some(wall + 1 + loads.len());
                contacts.push(Contact { a, b: wall + 1 + loads.len(), normal, room });
                loads.push(Load { mass: i128::from(front.mass), velocity: fine(velocity) });
            }
        }
        ahead.push(front);
        for &j in relations.of(i) {
            let j = j as usize;
            let Some(b) = near(j).filter(|&b| b > a) else {
                continue;
            };
            let other = &bodies[j];
            let apart = offset(body.motion.pos, other.motion.pos);
            // A body and one that pushes it may come closer by the room
            // between them: rounding leaves a few units even in a row
            // that moves as one, and that must not let the load go.
            let contact = if across_gap[i] == Some(j) || across_gap[j] == Some(i) {
                Some((0, apart, 0))
            } else if follows(body, other, margin) || follows(other, body, margin) {
                Some((0, apart, gap(body, other)))
            } else {
                hit(body, other).map(|(t, n)| (t, n, 0))
            };
            if let Some((t, n, room)) = contact {
                let limit = if i == root.body || j == root.body { time } else { 0 };
                if let Some(normal) = unit(n).filter(|_| t <= limit) {
                    contacts.push(Contact { a, b, normal, room });
                }
            }
        }
        for axis in 0..3 {
            let pos = body.motion.pos[axis];
            let toward = |sign: i64| [0, 1, 2].map(|k| if k == axis { sign * UNIT } else { 0 });
            if pos == body.walls.min[axis] {
                contacts.push(Contact { a, b: wall, normal: toward(1), room: 0 });
            }
            if pos == body.walls.max[axis] {
                contacts.push(Contact {
                    a,
                    b: wall,
                    normal: toward(-1),
                    room: 0,
                });
            }
        }
    }
    // The lightest mass (in `SHARE_BITS`), with this share of the mass of the
    // bodies ahead, and all inverse masses counted in its own. Masses are
    // below 2^32 for a body and far below 2^64 for the bodies ahead together.
    let inverse_with = |share: i128| -> (i128, Vec<i64>) {
        let own = members.iter().map(|&i| i128::from(bodies[i].mass) << SHARE_BITS);
        let ahead = loads.iter().map(|load| load.mass * share);
        let lightest = own.clone().chain(ahead.clone()).min().unwrap_or(1);
        let inverse = |mass: i128| ((lightest << INVERSE_BITS) / mass) as i64;
        (lightest, own.map(inverse).chain(std::iter::once(0)).chain(ahead.map(inverse)).collect())
    };
    let mut velocity = own.clone();
    velocity.push([0; 3]);
    velocity.extend(loads.iter().map(|load| load.velocity));
    let mut reached = vec![false; members.len()];
    let mut stack = Vec::new();
    let mut payers = Vec::new();
    // What a member holds goes to every body ahead of it, by mass and in
    // whole numbers: each member ahead takes the same change of velocity,
    // and one that pushes bodies outside the group holds their part.
    // Members are in key order.
    let mut gift = vec![[0i128; 3]; members.len()];
    let mut hold = vec![[0i128; 3]; members.len()];
    let (mut held_in, mut budget_in) = ([0i128; 3], 0u128);
    // What has been held for `HELD_TICKS` is released: handed to all
    // members alike, held for nobody, and what cannot be handed is dropped
    // (it never enters the ledger). `late`: those gifts, by member.
    let mut late = vec![[0i128; 3]; members.len()];
    // What is held after this estimate is as old as the oldest it took in.
    let mut age = 0;
    for (a, &i) in members.iter().enumerate().filter(|_| active) {
        let held = marks[i].held.map(i128::from);
        if held == [0; 3] {
            continue;
        }
        budget_in += u128::from(marks[i].budget);
        reached.fill(false);
        payers.clear();
        let pushed = |i: usize| relations.of(i).iter().map(|&x| x as usize).filter(move |&x| follows(&bodies[i], &bodies[x], margin)).filter_map(&near);
        stack.extend(pushed(i));
        let mut total = i128::from(ahead[a].mass);
        while let Some(l) = stack.pop() {
            if std::mem::replace(&mut reached[l], true) {
                continue;
            }
            payers.push(l);
            total += i128::from(mass_of(&bodies[members[l]])) + i128::from(ahead[l].mass);
            stack.extend(pushed(members[l]));
        }
        let expired = marks[i].age >= HELD_TICKS;
        if !expired {
            age = age.max(marks[i].age);
            for k in 0..3 {
                held_in[k] += held[k];
            }
        }
        // Nobody ahead, or held too long: to all members alike, itself
        // included.
        let around = total == 0 || expired;
        if around {
            payers.clear();
            payers.extend(0..members.len());
            total = members.iter().map(|&i| i128::from(mass_of(&bodies[i]))).sum();
        }
        // No member is handed more than brings it to the speed of the one
        // that holds (of the fastest member, if it is for the bodies
        // around), give or take what rounding leaves between the bodies of
        // one row. A push never makes a body faster than what pushes it,
        // whatever the masses in the records say. The rest stays in the
        // ledger below.
        let change = held.map(|h| h / total);
        let size: i128 = held.iter().map(|h| h * h).sum();
        let along = |m: usize| -> i128 { (0..3).map(|k| i128::from(bodies[m].off[k]) * held[k]).sum() };
        let lead = if around { members.iter().map(|&m| along(m)).max().unwrap_or(0) } else { along(i) };
        let top = lead + i128::from(IDLE) * size.isqrt();
        payers.sort_unstable();
        for &l in &payers {
            let on = if around { 0 } else { i128::from(ahead[l].mass) };
            let part = ((top - along(members[l])).max(0) * total).min(size);
            for k in 0..3 {
                if expired {
                    late[l][k] += change[k] * part / size;
                } else {
                    gift[l][k] += change[k] * part / size;
                    hold[l][k] += change[k] * on * part / size;
                }
            }
        }
        let part = ((top - lead).max(0) * total).min(size);
        for k in (0..3).filter(|_| !around) {
            hold[a][k] += change[k] * i128::from(ahead[a].mass) * part / size;
        }
    }
    for l in 0..members.len() {
        // What is not handed on stays in the ledger below: with a member
        // that holds for bodies outside the group, or else it is dropped.
        // Of what is released only the part handed on enters the ledger.
        if let Attempt::Part(of, within) = attempt {
            gift[l] = gift[l].map(|v| v * of.min(within) as i128 / within as i128);
            late[l] = late[l].map(|v| v * of.min(within) as i128 / within as i128);
        }
        for k in 0..3 {
            held_in[k] += late[l][k] * i128::from(mass_of(&bodies[members[l]]));
            gift[l][k] += late[l][k];
        }
        velocity[l] = add(velocity[l], fine(gift[l].map(|v| v as i64)));
        // The bodies ahead count as if they had what is held for them.
        if let Some(at) = ahead[l].at {
            velocity[at] = add(velocity[at], hold[l].map(|v| round_div_wide(v << (FINE_BITS - LENGTH_BITS), i128::from(ahead[l].mass)) as i64));
        }
    }
    // The velocities, the impulse of every contact, and the mass it counts in.
    let run = |contacts: &[Contact], share: i128| {
        let (lightest, inverse) = inverse_with(share);
        let (solved, impulses) = project(contacts, &inverse, &velocity);
        (solved, impulses, lightest)
    };
    let (mut solved, mut impulses, mut lightest) = run(&contacts, 1 << SHARE_BITS);
    // The members may gain the energy that came with the momentum handed
    // to them and no more. If they would, count only as much of the mass
    // ahead as leaves them within it: the largest such share, to 1/4096.
    let allowed = (budget_in as i128) << (2 * (FINE_BITS - LENGTH_BITS));
    let risen = |solved: &[Fine3]| {
        let gain: i128 = members.iter().enumerate().map(|(l, &i)| i128::from(bodies[i].mass) * (wide_dot(solved[l], solved[l]) - wide_dot(own[l], own[l]))).sum();
        gain > allowed
    };
    let mut share = 1i128 << SHARE_BITS;
    if !loads.is_empty() && risen(&solved) {
        let (mut low, mut high) = (0, share);
        for _ in 0..SHARE_BITS {
            let middle = (low + high) / 2;
            if risen(&run(&contacts, middle).0) {
                high = middle;
            } else {
                low = middle;
            }
        }
        share = low;
        (solved, impulses, lightest) = if share > 0 {
            run(&contacts, share)
        } else {
            let own_only: Vec<Contact> = contacts.iter().filter(|c| c.b <= wall).copied().collect();
            run(&own_only, 1 << SHARE_BITS)
        };
    }
    // What will be stored, and the energy check of every estimate, in whole
    // numbers (1/256 units; mass times squared speed in `u128`). The bodies'
    // velocities here are exact: nothing of them is outside this sum. An
    // estimate that would leave its members more energy than they had is
    // rounded towards zero instead (each member loses less than 1/256 unit
    // of speed per axis, and no member gains any), and if that is still
    // more, it changes nothing. With a push that is held the ledger below
    // decides: there the members may gain what came with the momentum.
    let energy = |ends: &[Fixed3]| -> u128 {
        let squared = |v: &Fixed3| v.iter().map(|c| i128::from(*c).pow(2) as u128).sum::<u128>();
        members.iter().zip(ends).map(|(&i, end)| u128::from(mass_of(&bodies[i])) * squared(end)).sum()
    };
    let starts: Vec<Fixed3> = members.iter().map(|&i| bodies[i].off).collect();
    let before = energy(&starts);
    let mut ends: Vec<Fixed3> = solved[..members.len()].iter().map(|&v| to_fixed(v)).collect();
    if !active && energy(&ends) > before {
        ends = solved[..members.len()].iter().map(|v| v.map(|c| c / (FINE / ONE))).collect();
        if energy(&ends) > before {
            ends = starts;
            solved[..members.len()].copy_from_slice(&own);
        }
    }
    // The ledger of a held push, in whole numbers of what will be stored.
    // Momentum: what the members had and held is what they have and hold
    // afterwards, exactly, along every axis on which no member touches a
    // wall. Energy: what the members gain is at most what came in with the
    // momentum they were handed; what is left goes on with what they hold.
    let mut budget = vec![0u64; members.len()];
    if active {
        // What the bodies ahead took is the impulse of their contact. (The
        // change of their velocity would not do: with a great mass it is
        // below 1/2^24 unit.)
        for (contact, impulse) in contacts.iter().zip(&impulses).filter(|(c, _)| c.b > wall && share > 0) {
            for k in 0..3 {
                let taken = (impulse * i128::from(contact.normal[k])) >> UNIT_BITS;
                hold[contact.a][k] -= round_div_wide(taken * lightest, 1 << (SHARE_BITS + FINE_BITS - LENGTH_BITS));
            }
        }
        let mut left = held_in;
        let mut walled = [false; 3];
        for (l, &i) in members.iter().enumerate() {
            let (body, end, mass) = (&bodies[i], ends[l], i128::from(mass_of(&bodies[i])));
            for k in 0..3 {
                left[k] += mass * i128::from(body.off[k] - end[k]) - hold[l][k];
                walled[k] |= body.motion.pos[k] == body.walls.min[k] || body.motion.pos[k] == body.walls.max[k];
            }
        }
        // What rounding left over and what was not handed on: with the
        // first member that holds for bodies outside the group. Without
        // one it stays with the first member that held, for the bodies
        // around, unless it is less than 1/256 of velocity for every
        // member: that is dropped, like the rounding of any estimate.
        let all_mass: i128 = members.iter().map(|&i| i128::from(mass_of(&bodies[i]))).sum();
        let free = |k: &usize| !walled[*k];
        let keeps = if let Some(l) = ahead.iter().position(|f| f.mass > 0) {
            Some(l)
        } else if (0..3).filter(free).all(|k| left[k].abs() <= all_mass) {
            None
        } else {
            members.iter().position(|&i| marks[i].held != [0; 3])
        };
        if let Some(l) = keeps {
            for k in (0..3).filter(free) {
                hold[l][k] += left[k];
            }
        }
        let after = energy(&ends);
        if before + budget_in < after {
            return Err((budget_in, after - before));
        }
        let weight = |l: usize| hold[l].iter().map(|v| v.unsigned_abs()).sum::<u128>();
        let all: u128 = (0..members.len()).map(weight).sum();
        let pool = before + budget_in - after;
        for (l, b) in budget.iter_mut().enumerate().filter(|_| all > 0) {
            // Rounded down, and never more than fits.
            *b = (pool.min(u128::from(u64::MAX)) * weight(l) / all) as u64;
        }
    }
    // Advance to contact, then use the same fraction of the remaining
    // tick for everyone. A stationary neighbour can move only half the
    // margin. Shortening only its path would crush it under the striker.
    let fastest = solved[..members.len()].iter().map(|&v| fine_length(v)).max().unwrap_or(0).max(FINE);
    let half_margin = i64::from(params.contact_margin.max(0)) * (FINE / 2);
    let remaining = (UNIT - time).min(ratio(half_margin, fastest));
    let mut estimates = Vec::with_capacity(members.len());
    for (l, &i) in members.iter().enumerate() {
        let mut mark = marks[i];
        mark.group = number;
        if holds && !active {
            mark.budget /= 2;
        }
        if active {
            mark.held = hold[l].map(|v| v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64);
            mark.budget = if mark.held == [0; 3] { 0 } else { budget[l] };
            mark.age = if mark.held == [0; 3] { 0 } else { age };
            mark.front = ahead[l].mass;
            mark.pace = ends[l].map(i64::abs);
            mark.fresh = true;
        }
        let end = [0, 1, 2].map(|k| {
            let path = i128::from(own[l][k]) * i128::from(time) + i128::from(solved[l][k]) * i128::from(remaining);
            round_shift_wide(path, UNIT_BITS + FINE_BITS - LENGTH_BITS)
        });
        estimates.push(Estimate { body: i, off: ends[l], end, mark });
    }
    if !holds {
        // No records (`ResolverConfig::impact_holds` is off), or too fast
        // for one: see `record::is_calm`.
        for e in &mut estimates {
            e.mark = Mark { load: e.mark.load, group: number, ..Mark::default() };
        }
        return Ok(estimates);
    }
    // An estimate for what is held has no strike: its bodies lie along the
    // way its root moves, and it leaves the mass behind them as it is.
    if !root.strikes && bodies[root.body].disp == [0; 3] {
        return Ok(estimates);
    }
    // The mass behind each member: its own (with that of its pushers
    // outside) and that of every member farther back along the strike.
    // Whole numbers; members level with each other get the same.
    let (origin, way) = (bodies[root.body].motion.pos, bodies[root.body].disp);
    let along = |i: usize| -> i64 { (0..3).map(|k| (i64::from(bodies[i].motion.pos[k]) - i64::from(origin[k])) * i64::from(way[k])).sum() };
    let mut row: Vec<(i64, usize)> = members.iter().enumerate().map(|(l, &i)| (along(i), l)).collect();
    row.sort_unstable();
    let (mut behind, mut at) = (0u64, 0);
    while root.strikes && at < row.len() {
        let level = row[at..].iter().take_while(|e| e.0 == row[at].0).count();
        for &(_, l) in &row[at..at + level] {
            estimates[l].mark.behind = (behind + whole[l]).min(u64::from(u32::MAX)) as u32;
        }
        behind += row[at..at + level].iter().map(|&(_, l)| whole[l]).sum::<u64>();
        at += level;
    }
    // And the mass ahead of each: the members farther along the strike, and
    // what the bodies it pushes outside the group have ahead of them.
    let (mut beyond, mut end) = (0u64, row.len());
    while end > 0 {
        let level = row[..end].iter().rev().take_while(|e| e.0 == row[end - 1].0).count();
        for &(_, l) in &row[end - level..end] {
            estimates[l].mark.ahead = (beyond + ahead[l].mass).min(u64::from(u32::MAX)) as u32;
        }
        beyond += row[end - level..end].iter().map(|&(_, l)| u64::from(mass_of(&bodies[members[l]])) + ahead[l].mass).sum::<u64>();
        end -= level;
    }
    Ok(estimates)
}

/// `num / den` to the nearest whole number, halves away from zero.
fn round_div_wide(num: i128, den: i128) -> i128 {
    (num + num.signum() * (den / 2)) / den
}

/// The wall is an extra body with zero inverse mass.
#[derive(Clone, Copy)]
struct Contact {
    a: usize,
    b: usize,
    normal: Fixed3,
    /// How much closer the two may come in the tick (see `fine`): the gap
    /// between them where a contact is only expected.
    room: i64,
}

impl Contact {
    /// Below zero: they come closer than they may.
    fn spare(&self, v: &[Fine3]) -> i128 {
        i128::from(fine_along(self.normal, sub(v[self.a], v[self.b]))) + i128::from(self.room)
    }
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
// Returns the speeds and the impulse of every contact.
fn project(contacts: &[Contact], inverse: &[i64], initial: &[Fine3]) -> (Vec<Fine3>, Vec<i128>) {
    let mut v = initial.to_vec();
    let mut delta = vec![[0i128; 3]; v.len()];
    let mut impulse = vec![0i128; contacts.len()];
    let mut direction = impulse.clone();
    let mut residual = impulse.clone();
    let mut previous_norm = 0;
    for _ in 0..(contacts.len() * 3 + 4).min(128) {
        let mut norm = 0;
        for ((c, r), &p) in contacts.iter().zip(&mut residual).zip(&impulse) {
            *r = -c.spare(&v);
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
            slope -= c.spare(&v) * d;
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
    (v, impulse)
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
                        contacts.extend(unit(n).map(|normal| Contact { a, b, normal, room: 0 }));
                    }
                }
            }
            let (solved, _) = project(&contacts, &inverse, &velocity);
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
