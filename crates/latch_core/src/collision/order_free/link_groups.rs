//! Spheres joined by links, solved together.
//!
//! The links of one connected group are solved in one go, exactly, in every
//! pass. Solving each link alone would let a pull travel only one link per
//! pass: the end of a chain of 200 would not know for 20 ticks that its
//! start is held, and the chain would stretch like rubber.
//!
//! So a group counts as one neighbour, however long it is: a server that
//! holds one body of it needs copies of all of it.

use super::body::Body;
use super::fixed::{from_units, sub, Fixed3};
use super::link_solve::{LinkMatrix, Vec3};
use super::solver::PassState;
use crate::collision::{DistanceLink, ResolverError, SphereParams};
use crate::scheduler::Key;
use rayon::prelude::*;
use std::collections::HashMap;

/// A tick is cut into steps in which no link turns by more than about this
/// (in radians), so a whip's end is followed around its bend, and a taut
/// chain swings sideways by no more than this much of a full turn.
const MOST_TURN: f64 = 0.4;

/// But into no more steps than this; beyond, the links are still held, but
/// the motion loses energy.
const MOST_STEPS: f64 = 64.0;

/// Most rounds in which a step is fitted to the links. Each makes the error
/// many times smaller; 3 usually do.
const FIT_ROUNDS: usize = 20;

/// A link entity.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Link {
    pub key: u64,
    pub link: DistanceLink,
}

/// A link between two members of a group (indices into `Group::members`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Joined {
    pub a: usize,
    pub b: usize,
    pub length: f64,
}

/// Bodies connected by links. An immovable body passes nothing on, so it
/// does not connect what hangs on it: it is a member of several groups.
struct Group {
    members: Vec<u32>,
    links: Vec<Joined>,
    matrix: LinkMatrix,
}

/// What the links of a group do to one of its members in one pass.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LinkPush {
    pub start: Fixed3,
    pub end: Fixed3,
    pub off: Fixed3,
}

/// All links of a tick. The result depends on the links' and bodies' keys,
/// never on the order they are stored in.
#[derive(Default)]
pub(crate) struct LinkGroups {
    groups: Vec<Group>,
    /// Linked pairs (body indices, smaller first), sorted.
    pairs: Vec<(u32, u32)>,
}

impl LinkGroups {
    /// Connect `bodies` by `links`, mark the linked ones, and replace their
    /// free path by the one their links allow. A group sleeps only if all
    /// of it does.
    pub fn build(mut links: Vec<Link>, bodies: &mut [Body], params: &SphereParams) -> Result<Self, ResolverError> {
        if links.is_empty() {
            return Ok(Self::default());
        }
        links.sort_unstable_by_key(|l| l.key);
        let index: HashMap<u64, u32> = bodies.iter().enumerate().map(|(i, b)| (b.key, i as u32)).collect();
        let mut ends = Vec::with_capacity(links.len());
        for Link { key, link } in links {
            if link.a == link.b || link.length == 0 {
                return Err(ResolverError::BadLink { key: Key(key), link });
            }
            if let (Some(&a), Some(&b)) = (index.get(&link.a.0), index.get(&link.b.0)) {
                ends.push((a, b, f64::from(link.length)));
            }
        }
        let mut pairs: Vec<(u32, u32)> = ends.iter().map(|&(a, b, _)| (a.min(b), a.max(b))).collect();
        pairs.sort_unstable();
        pairs.dedup();
        let groups: Vec<Group> = connected(&ends, bodies).into_iter().map(|links| Group::new(&links, &ends, bodies)).collect();
        for group in &groups {
            group.wake_together(bodies, params);
        }
        let moves: Vec<Vec<Motion>> = groups.par_iter().map(|g| g.free_motion(bodies, params)).collect();
        for (group, moves) in groups.iter().zip(moves) {
            for (&i, moved) in group.members.iter().zip(moves) {
                let body = &mut bodies[i as usize];
                if !body.immovable {
                    body.disp = body.inside_walls(moved.place.map(|v| v.round() as i32));
                    body.off = fixed(moved.velocity);
                }
            }
        }
        Ok(Self { groups, pairs })
    }

    /// Bodies `a` and `b` are linked with each other (and so do not collide).
    #[inline]
    pub fn joins(&self, a: u32, b: u32) -> bool {
        !self.pairs.is_empty() && self.pairs.binary_search(&(a.min(b), a.max(b))).is_ok()
    }

    /// No body is linked.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Body `i` is now body `to(i)` (the tick solves a part of the bodies:
    /// see `active`). Nothing else changes, so neither does any result.
    pub fn renumber(&mut self, to: impl Fn(u32) -> u32) {
        for group in &mut self.groups {
            group.members.iter_mut().for_each(|m| *m = to(*m));
        }
        for pair in &mut self.pairs {
            let (a, b) = (to(pair.0), to(pair.1));
            *pair = (a.min(b), a.max(b));
        }
        self.pairs.sort_unstable();
    }

    /// What the links do to every movable linked body, from the state
    /// `before`. Immovable bodies may be in several groups, others in one.
    pub fn pulls(&self, bodies: &[Body], before: &[PassState]) -> Vec<(u32, LinkPush)> {
        self.groups
            .par_iter()
            .flat_map_iter(|g| g.members.iter().copied().zip(g.pulls(bodies, before)))
            .filter(|&(i, _)| !bodies[i as usize].immovable)
            .collect()
    }
}

/// The links (indices into `ends`) of every group. Within a group they are
/// listed walking outward from one end, so that links which share a body are
/// near each other in the list and the matrix stays narrow.
fn connected(ends: &[(u32, u32, f64)], bodies: &[Body]) -> Vec<Vec<usize>> {
    // Links at each movable body, in key order.
    let mut at: HashMap<u32, Vec<usize>> = HashMap::new();
    for (l, &(a, b, _)) in ends.iter().enumerate() {
        for body in [a, b] {
            if !bodies[body as usize].immovable {
                at.entry(body).or_default().push(l);
            }
        }
    }
    let links_at = |body: u32| at.get(&body).map_or(&[][..], Vec::as_slice);
    let is_end = |l: usize| links_at(ends[l].0).len() <= 1 || links_at(ends[l].1).len() <= 1;
    let mut taken = vec![false; ends.len()];
    let mut groups = Vec::new();
    // Start at loose ends first; what is left has none (closed loops).
    for start in (0..ends.len()).filter(|&l| is_end(l)).chain(0..ends.len()) {
        if std::mem::replace(&mut taken[start], true) {
            continue;
        }
        let mut group = vec![start];
        let mut next = 0;
        while next < group.len() {
            let (a, b, _) = ends[group[next]];
            let mut around: Vec<usize> = links_at(a).iter().chain(links_at(b)).copied().filter(|&l| !taken[l]).collect();
            around.sort_unstable();
            for l in around {
                if !std::mem::replace(&mut taken[l], true) {
                    group.push(l);
                }
            }
            next += 1;
        }
        groups.push(group);
    }
    groups
}

impl Group {
    fn new(order: &[usize], ends: &[(u32, u32, f64)], bodies: &[Body]) -> Self {
        let mut members = Vec::new();
        let mut local = HashMap::new();
        let mut member = |body: u32| {
            *local.entry(body).or_insert_with(|| {
                members.push(body);
                members.len() - 1
            })
        };
        let links: Vec<Joined> =
            order.iter().map(|&l| Joined { a: member(ends[l].0), b: member(ends[l].1), length: ends[l].2 }).collect();
        let movable: Vec<bool> = members.iter().map(|&i| !bodies[i as usize].immovable).collect();
        let matrix = LinkMatrix::new(&links, &movable);
        Self { members, links, matrix }
    }

    fn body<'a>(&self, bodies: &'a [Body], member: usize) -> &'a Body {
        &bodies[self.members[member] as usize]
    }

    /// `what` of a link's end `a` minus that of its end `b`.
    fn by(&self, states: &[&PassState], link: &Joined, what: impl Fn(&PassState) -> Fixed3) -> Fixed3 {
        sub(what(states[link.a]), what(states[link.b]))
    }

    /// Mark the members as linked; if one is awake, all are.
    fn wake_together(&self, bodies: &mut [Body], params: &SphereParams) {
        let awake = self.members.iter().any(|&i| !bodies[i as usize].is_still());
        for &i in &self.members {
            let body = &mut bodies[i as usize];
            body.linked = true;
            if awake && body.asleep {
                body.asleep = false;
                body.set_free_path(params);
            }
        }
    }

    /// Offset from member `b`'s start to member `a`'s.
    fn start_offset(&self, bodies: &[Body], link: &Joined) -> Vec3 {
        let (a, b) = (self.body(bodies, link.a).motion.pos, self.body(bodies, link.b).motion.pos);
        [0, 1, 2].map(|k| f64::from(a[k]) - f64::from(b[k]))
    }

    /// Where every member goes, and how fast it is in the end, if nothing
    /// but the links is in the way: no link changes its length.
    ///
    /// The RATTLE scheme of molecular dynamics, which neither feeds nor
    /// drains a swinging chain: in every step links pull along the direction
    /// they had before it, then the velocities lose what is left of them
    /// along the links.
    fn free_motion(&self, bodies: &[Body], params: &SphereParams) -> Vec<Motion> {
        let members = self.members.iter().map(|&i| &bodies[i as usize]);
        if members.clone().all(Body::is_still) {
            return vec![Motion::default(); self.members.len()];
        }
        let weight: Vec<f64> = members.clone().map(|b| weight(b, true)).collect();
        let mut moving: Vec<Motion> =
            members.map(|b| Motion { place: [0.0; 3], velocity: b.motion.vel.map(f64::from) }).collect();
        let stored: Vec<Vec3> = self.links.iter().map(|l| self.start_offset(bodies, l)).collect();
        let lengths: Vec<f64> = stored.iter().copied().map(length).collect();
        let apart = |of: &[Vec3]| -> Vec<Vec3> {
            self.links.iter().zip(&stored).map(|(l, s)| [0, 1, 2].map(|k| s[k] + of[l.a][k] - of[l.b][k])).collect()
        };
        let wanted = self.fastest_turn(&stored, &moving, &weight, params) / MOST_TURN;
        let steps = wanted.ceil().clamp(1.0, MOST_STEPS);
        let half_kick = params.gravity.map(|g| f64::from(g) / steps / 2.0);
        let kick = |m: &mut Motion, weight: f64| {
            if weight > 0.0 {
                m.velocity = [0, 1, 2].map(|k| m.velocity[k] + half_kick[k]);
            }
        };
        for _ in 0..steps as usize {
            let before = apart(&moving.iter().map(|m| m.place).collect::<Vec<_>>());
            moving.iter_mut().zip(&weight).for_each(|(m, &w)| kick(m, w));
            let free: Vec<Vec3> =
                moving.iter().map(|m| [0, 1, 2].map(|k| m.place[k] + m.velocity[k] / steps)).collect();
            // If links turn too far for that, they pull along where they end
            // up, which always holds them together but drains energy.
            let fit = |by_end| self.fit(&free, &weight, &before, &lengths, by_end, &apart);
            let gentle = if wanted <= MOST_STEPS { fit(false) } else { Err(Vec::new()) };
            let places = gentle.unwrap_or_else(|_| fit(true).unwrap_or_else(|closest| closest));
            for (m, place) in moving.iter_mut().zip(&places) {
                *m = Motion { place: *place, velocity: [0, 1, 2].map(|k| (place[k] - m.place[k]) * steps) };
            }
            moving.iter_mut().zip(&weight).for_each(|(m, &w)| kick(m, w));
            let normals: Vec<Vec3> = apart(&places).into_iter().map(direction).collect();
            let speeds: Vec<f64> = self
                .links
                .iter()
                .zip(&normals)
                .map(|(l, n)| (0..3).map(|k| n[k] * (moving[l.a].velocity[k] - moving[l.b].velocity[k])).sum())
                .collect();
            for (m, push) in moving.iter_mut().zip(self.matrix.solve(&self.links, &normals, &speeds, &weight)) {
                m.velocity = [0, 1, 2].map(|k| m.velocity[k] + push[k]);
            }
        }
        moving
    }

    /// How far the fastest link turns in this tick, in radians: by the
    /// speed of its ends, or by swinging to and fro like a taut string (a
    /// light body between a heavy one and its support does so many times a
    /// tick).
    fn fastest_turn(&self, stored: &[Vec3], moving: &[Motion], weight: &[f64], params: &SphereParams) -> f64 {
        let normals: Vec<Vec3> = stored.iter().copied().map(direction).collect();
        let fall = |m: usize| if weight[m] > 0.0 { params.gravity.map(f64::from) } else { [0.0; 3] };
        let turns: Vec<f64> = self
            .links
            .iter()
            .zip(stored)
            .map(|(l, s)| {
                let (v, w) = (moving[l.a].velocity, moving[l.b].velocity);
                length([0, 1, 2].map(|k| v[k] - w[k])) / length(*s).max(1.0)
            })
            .collect();
        // What each link has to hold: the pull of gravity and the turning.
        let holds: Vec<f64> = (0..stored.len())
            .map(|i| {
                let (l, n) = (&self.links[i], normals[i]);
                let (a, b) = (fall(l.a), fall(l.b));
                (0..3).map(|k| n[k] * (a[k] - b[k])).sum::<f64>() + turns[i] * turns[i] * length(stored[i])
            })
            .collect();
        let tensions = self.matrix.pulls(&normals, &holds, weight);
        (0..stored.len())
            .map(|i| {
                let l = &self.links[i];
                let swing = 2.0 * tensions[i].abs() * (weight[l.a] + weight[l.b]) / length(stored[i]).max(1.0);
                turns[i].max(swing.sqrt())
            })
            .fold(0.0, f64::max)
    }

    /// Move the members from their `free` places so that every link has its
    /// length; the closest found if `FIT_ROUNDS` rounds are not enough. Links
    /// pull along their direction `before` the step, or the one at its end.
    fn fit(
        &self,
        free: &[Vec3],
        weight: &[f64],
        before: &[Vec3],
        lengths: &[f64],
        by_end: bool,
        apart: &dyn Fn(&[Vec3]) -> Vec<Vec3>,
    ) -> Result<Vec<Vec3>, Vec<Vec3>> {
        let mut places = free.to_vec();
        for _ in 0..FIT_ROUNDS {
            let (normals, errors): (Vec<Vec3>, Vec<f64>) = apart(&places)
                .into_iter()
                .zip(before.iter().zip(lengths))
                .map(|(end, (&start, &long))| pull(if by_end { end } else { start }, long, end))
                .unzip();
            if errors.iter().all(|e| e.abs() < 1e-5) {
                return Ok(places);
            }
            for (place, push) in places.iter_mut().zip(self.matrix.solve(&self.links, &normals, &errors, weight)) {
                *place = [0, 1, 2].map(|k| place[k] + push[k]);
            }
        }
        Err(places)
    }

    /// What puts every link back to its length at the start, and keeps it
    /// from changing until the end.
    fn pulls(&self, bodies: &[Body], before: &[PassState]) -> Vec<LinkPush> {
        let states: Vec<&PassState> = self.members.iter().map(|&i| &before[i as usize]).collect();
        let is_free = |m: usize| !self.body(bodies, m).asleep || states[m].struck;
        let mut out = vec![LinkPush::default(); states.len()];
        if !(0..states.len()).any(is_free) {
            return out;
        }
        let weights: Vec<f64> = (0..states.len()).map(|m| weight(self.body(bodies, m), is_free(m))).collect();
        let solve = |weights: &[f64], pulls: &dyn Fn(&Joined) -> (Vec3, f64)| {
            let (normals, errors): (Vec<Vec3>, Vec<f64>) = self.links.iter().map(pulls).unzip();
            self.matrix.solve(&self.links, &normals, &errors, weights)
        };
        // Places are put right as if all weighed the same: to make up for one
        // rounded unit in the length of a straight chain, moving the heavy
        // ball at its end by that unit is better than bending the chain,
        // although the true masses would have it so.
        let even: Vec<f64> = weights.iter().map(|&w| if w > 0.0 { 1.0 } else { 0.0 }).collect();
        let start_of = |l: &Joined| {
            let (stored, shift) = (self.start_offset(bodies, l), units(sub(states[l.a].shift, states[l.b].shift)));
            [0, 1, 2].map(|k| stored[k] + shift[k])
        };
        let starts = solve(&even, &|l| {
            let start = start_of(l);
            (direction(start), length(start) - l.length)
        });
        let ends = solve(&even, &|l| {
            let (start, by) = (start_of(l), units(sub(self.by(&states, l, |s| s.end), self.by(&states, l, |s| s.shift))));
            let end = [0, 1, 2].map(|k| start[k] + by[k]);
            pull(end, length(start), end)
        });
        // The velocities fit the links (see `free_motion`) until contacts
        // change them; the links take back what changed along them.
        let offs = solve(&weights, &|l| {
            let path = sub(from_units(self.body(bodies, l.a).disp), from_units(self.body(bodies, l.b).disp));
            let (stored, path) = (self.start_offset(bodies, l), units(path));
            let n = direction([0, 1, 2].map(|k| stored[k] + path[k]));
            let free = sub(self.body(bodies, l.a).off, self.body(bodies, l.b).off);
            let changed = units(sub(self.by(&states, l, |s| s.off), free));
            (n, n[0] * changed[0] + n[1] * changed[1] + n[2] * changed[2])
        });
        for (out, ((start, end), off)) in out.iter_mut().zip(starts.into_iter().zip(ends).zip(offs)) {
            *out = LinkPush { start: fixed(start), end: fixed(end), off: fixed(off) };
        }
        out
    }
}

/// How easily a body moves: one over its mass.
fn weight(body: &Body, free: bool) -> f64 {
    if body.immovable || !free { 0.0 } else { 1.0 / f64::from(body.mass) }
}

fn length(v: Vec3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Where a member goes and how fast it is, in units (per tick).
#[derive(Clone, Copy, Debug, Default)]
struct Motion {
    place: Vec3,
    velocity: Vec3,
}

/// Two joined centres in one point have no direction: any will do.
fn direction(v: Vec3) -> Vec3 {
    let long = length(v);
    if long > 0.0 { v.map(|c| c / long) } else { [0.0, 1.0, 0.0] }
}

/// The direction (`along`) a link pulls in, and how far its ends must come
/// together in it for the link, now reaching to `end`, to be `long`.
fn pull(along: Vec3, long: f64, end: Vec3) -> (Vec3, f64) {
    let (n, now) = (direction(along), length(end));
    let turned = (n[0] * end[0] + n[1] * end[1] + n[2] * end[2]) / now.max(1.0);
    (n, (now - long) / turned.max(0.5))
}

fn units(v: Fixed3) -> Vec3 {
    v.map(|c| c as f64 / 256.0)
}

fn fixed(v: Vec3) -> Fixed3 {
    v.map(|c| (c * 256.0).round() as i64)
}
