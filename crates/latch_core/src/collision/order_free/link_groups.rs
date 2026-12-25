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
use super::link_solve::{LinkMatrix, MatrixWork, ShapeWork, Vec3};
use super::memory::filled;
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
#[derive(Default)]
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
/// never on the order they are stored in. Kept from tick to tick for its
/// memory only: `build` replaces everything in it.
#[derive(Default)]
pub(crate) struct LinkGroups {
    /// This tick's are the first `count`; the others wait to be used again.
    groups: Vec<Group>,
    count: usize,
    /// Linked pairs (body indices, smaller first), sorted.
    pairs: Vec<(u32, u32)>,
    building: Building,
}

/// Two linked bodies and the length of their link.
type Ends = (u32, u32, f64);

/// What `LinkGroups::build` works in.
#[derive(Default)]
struct Building {
    index: HashMap<u64, u32>,
    ends: Vec<Ends>,
    at: LinksAt,
    taken: Vec<bool>,
    /// The links (indices into `ends`) of the group being made.
    order: Vec<usize>,
    around: Vec<usize>,
    /// Every body's place in the group being made, or `NOT_IN`.
    member: Vec<u32>,
    movable: Vec<bool>,
    shape: ShapeWork,
}

const NOT_IN: u32 = u32::MAX;

/// The links at each movable body, in key order.
#[derive(Default)]
struct LinksAt {
    /// Those of body `i` are `links[starts[i]..starts[i + 1]]`.
    starts: Vec<usize>,
    links: Vec<usize>,
}

impl LinksAt {
    fn set(&mut self, ends: &[Ends], bodies: &[Body]) {
        // While the lists are filled, the end of body `i` is `starts[i + 1]`.
        let starts = filled(&mut self.starts, bodies.len() + 2, 0);
        let each = || ends.iter().enumerate().flat_map(|(l, &(a, b, _))| [(l, a as usize), (l, b as usize)]).filter(|&(_, i)| !bodies[i].immovable);
        each().for_each(|(_, i)| starts[i + 2] += 1);
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let links = filled(&mut self.links, starts[bodies.len() + 1], 0);
        for (l, i) in each() {
            links[starts[i + 1]] = l;
            starts[i + 1] += 1;
        }
    }

    fn of(&self, body: u32) -> &[usize] {
        &self.links[self.starts[body as usize]..self.starts[body as usize + 1]]
    }
}

/// What the groups' solves work in, one entry per group. Scratch space.
#[derive(Default)]
pub(crate) struct LinkWork(Vec<GroupWork>);

impl LinkWork {
    /// One for each of `count` groups.
    fn of(&mut self, count: usize) -> &mut [GroupWork] {
        if self.0.len() < count {
            self.0.resize_with(count, GroupWork::default);
        }
        &mut self.0[..count]
    }
}

/// Every list has one entry per member or per link of the group.
#[derive(Default)]
struct GroupWork {
    /// Per member: where it goes and how fast (`Group::free_motion`), and
    /// what the links do to it (`Group::pulls`).
    moving: Vec<Motion>,
    pushes: Vec<LinkPush>,
    weight: Vec<f64>,
    even: Vec<f64>,
    free: Vec<Vec3>,
    places: Vec<Vec3>,
    /// Per link.
    stored: Vec<Vec3>,
    lengths: Vec<f64>,
    before: Vec<Vec3>,
    turns: Vec<f64>,
    solve: SolveWork,
}

/// What one solve of a group's links works in.
#[derive(Default)]
struct SolveWork {
    normals: Vec<Vec3>,
    errors: Vec<f64>,
    matrix: MatrixWork,
    /// How far each member moves: the answer.
    moved: Vec<Vec3>,
}

/// Replace what is in `list`.
fn set<T>(list: &mut Vec<T>, new: impl IntoIterator<Item = T>) {
    list.clear();
    list.extend(new);
}

impl LinkGroups {
    /// Connect `bodies` by `links`, mark the linked ones, and replace their
    /// free path by the one their links allow. A group sleeps only if all
    /// of it does.
    pub fn build(&mut self, links: &mut [Link], bodies: &mut [Body], params: &SphereParams, work: &mut LinkWork) -> Result<(), ResolverError> {
        self.count = 0;
        self.pairs.clear();
        if links.is_empty() {
            return Ok(());
        }
        links.sort_unstable_by_key(|l| l.key);
        let Building { index, ends, .. } = &mut self.building;
        index.clear();
        index.extend(bodies.iter().enumerate().map(|(i, b)| (b.key, i as u32)));
        ends.clear();
        for &mut Link { key, link } in links {
            if link.a == link.b || link.length == 0 {
                return Err(ResolverError::BadLink { key: Key(key), link });
            }
            if let (Some(&a), Some(&b)) = (index.get(&link.a.0), index.get(&link.b.0)) {
                ends.push((a, b, f64::from(link.length)));
            }
        }
        self.pairs.extend(ends.iter().map(|&(a, b, _)| (a.min(b), a.max(b))));
        self.pairs.sort_unstable();
        self.pairs.dedup();
        self.connect(bodies);
        let groups = &self.groups[..self.count];
        for group in groups {
            group.wake_together(bodies, params);
        }
        let work = work.of(groups.len());
        groups.par_iter().zip(&mut *work).for_each(|(g, work)| g.free_motion(bodies, params, work));
        for (group, work) in groups.iter().zip(work) {
            for (&i, moved) in group.members.iter().zip(&work.moving) {
                let body = &mut bodies[i as usize];
                if !body.immovable {
                    body.disp = body.inside_walls(moved.place.map(|v| v.round() as i32));
                    body.off = fixed(moved.velocity);
                }
            }
        }
        Ok(())
    }

    /// Bodies `a` and `b` are linked with each other (and so do not collide).
    #[inline]
    pub fn joins(&self, a: u32, b: u32) -> bool {
        !self.pairs.is_empty() && self.pairs.binary_search(&(a.min(b), a.max(b))).is_ok()
    }

    /// No body is linked.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Body `i` is now body `to(i)` (the tick solves a part of the bodies:
    /// see `active`). Nothing else changes, so neither does any result.
    pub fn renumber(&mut self, to: impl Fn(u32) -> u32) {
        for group in &mut self.groups[..self.count] {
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
    pub fn pulls<'a>(&'a self, bodies: &'a [Body], before: &[PassState], work: &'a mut LinkWork) -> impl Iterator<Item = (u32, LinkPush)> + 'a {
        let groups = &self.groups[..self.count];
        let work = work.of(groups.len());
        if !groups.is_empty() {
            groups.par_iter().zip(&mut *work).for_each(|(g, work)| g.pulls(bodies, before, work));
        }
        groups
            .iter()
            .zip(&*work)
            .flat_map(|(g, work)| g.members.iter().copied().zip(work.pushes.iter().copied()))
            .filter(|&(i, _)| !bodies[i as usize].immovable)
    }

    /// Make the groups of `building.ends`. Within a group the links are
    /// listed walking outward from one end, so that links which share a body
    /// are near each other in the list and the matrix stays narrow.
    fn connect(&mut self, bodies: &[Body]) {
        let Self { groups, count, building, .. } = self;
        let Building { ends, at, taken, order, around, member, movable, shape, .. } = building;
        at.set(ends, bodies);
        filled(taken, ends.len(), false);
        filled(member, bodies.len(), NOT_IN);
        let is_end = |l: usize| at.of(ends[l].0).len() <= 1 || at.of(ends[l].1).len() <= 1;
        // Start at loose ends first; what is left has none (closed loops).
        for start in (0..ends.len()).filter(|&l| is_end(l)).chain(0..ends.len()) {
            if std::mem::replace(&mut taken[start], true) {
                continue;
            }
            set(order, [start]);
            let mut next = 0;
            while next < order.len() {
                let (a, b, _) = ends[order[next]];
                set(around, at.of(a).iter().chain(at.of(b)).copied().filter(|&l| !taken[l]));
                around.sort_unstable();
                for &l in &*around {
                    if !std::mem::replace(&mut taken[l], true) {
                        order.push(l);
                    }
                }
                next += 1;
            }
            if groups.len() == *count {
                groups.push(Group::default());
            }
            groups[*count].set(order, ends, bodies, member, movable, shape);
            *count += 1;
        }
    }
}

impl Group {
    /// Become the group of the links `order`. `member` is `NOT_IN` for every
    /// body, before and after.
    fn set(&mut self, order: &[usize], ends: &[Ends], bodies: &[Body], member: &mut [u32], movable: &mut Vec<bool>, shape: &mut ShapeWork) {
        let Self { members, links, matrix } = self;
        members.clear();
        let mut place = |body: u32| {
            let place = &mut member[body as usize];
            if *place == NOT_IN {
                *place = members.len() as u32;
                members.push(body);
            }
            *place as usize
        };
        set(links, order.iter().map(|&l| Joined { a: place(ends[l].0), b: place(ends[l].1), length: ends[l].2 }));
        members.iter().for_each(|&i| member[i as usize] = NOT_IN);
        set(movable, members.iter().map(|&i| !bodies[i as usize].immovable));
        matrix.set(links, movable, shape);
    }

    fn body<'a>(&self, bodies: &'a [Body], member: usize) -> &'a Body {
        &bodies[self.members[member] as usize]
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
    ///
    /// Leaves the answer in `work.moving`.
    fn free_motion(&self, bodies: &[Body], params: &SphereParams, work: &mut GroupWork) {
        let GroupWork { moving, weight, free, places, stored, lengths, before, turns, solve, .. } = work;
        let members = self.members.iter().map(|&i| &bodies[i as usize]);
        if members.clone().all(Body::is_still) {
            filled(moving, self.members.len(), Motion::default());
            return;
        }
        set(weight, members.clone().map(|b| ease(b, true)));
        set(moving, members.map(|b| Motion { place: [0.0; 3], velocity: b.motion.vel.map(f64::from) }));
        set(stored, self.links.iter().map(|l| self.start_offset(bodies, l)));
        set(lengths, stored.iter().copied().map(length));
        let wanted = self.fastest_turn(stored, moving, weight, params, turns, solve) / MOST_TURN;
        let steps = wanted.ceil().clamp(1.0, MOST_STEPS);
        let half_kick = params.gravity.map(|g| f64::from(g) / steps / 2.0);
        let kick = |m: &mut Motion, weight: f64| {
            if weight > 0.0 {
                m.velocity = [0, 1, 2].map(|k| m.velocity[k] + half_kick[k]);
            }
        };
        for _ in 0..steps as usize {
            set(before, self.links.iter().zip(&*stored).map(|(l, &s)| apart(s, moving[l.a].place, moving[l.b].place)));
            moving.iter_mut().zip(&*weight).for_each(|(m, &w)| kick(m, w));
            set(free, moving.iter().map(|m| [0, 1, 2].map(|k| m.place[k] + m.velocity[k] / steps)));
            // If links turn too far for that, they pull along where they end
            // up, which always holds them together but drains energy.
            let given = Fit { free, weight, stored, before, lengths };
            let gentle = wanted <= MOST_STEPS && self.fit(given, false, places, solve);
            if !gentle {
                self.fit(given, true, places, solve);
            }
            for (m, place) in moving.iter_mut().zip(&*places) {
                *m = Motion { place: *place, velocity: [0, 1, 2].map(|k| (place[k] - m.place[k]) * steps) };
            }
            moving.iter_mut().zip(&*weight).for_each(|(m, &w)| kick(m, w));
            self.solve(weight, solve, |i, l| {
                let n = direction(apart(stored[i], places[l.a], places[l.b]));
                (n, (0..3).map(|k| n[k] * (moving[l.a].velocity[k] - moving[l.b].velocity[k])).sum())
            });
            for (m, push) in moving.iter_mut().zip(&solve.moved) {
                m.velocity = [0, 1, 2].map(|k| m.velocity[k] + push[k]);
            }
        }
    }

    /// Solve the links' equations. `asks` gives the direction a link (and
    /// its index) pulls in and how far its ends must come together in it.
    /// Leaves how far each member moves in `work.moved`.
    fn solve(&self, weight: &[f64], work: &mut SolveWork, asks: impl Fn(usize, &Joined) -> (Vec3, f64)) {
        let SolveWork { normals, errors, matrix, moved } = work;
        normals.clear();
        errors.clear();
        for (i, link) in self.links.iter().enumerate() {
            let (normal, error) = asks(i, link);
            normals.push(normal);
            errors.push(error);
        }
        self.matrix.solve(&self.links, normals, errors, weight, matrix, moved);
    }

    /// How far the fastest link turns in this tick, in radians: by the
    /// speed of its ends, or by swinging to and fro like a taut string (a
    /// light body between a heavy one and its support does so many times a
    /// tick).
    fn fastest_turn(&self, stored: &[Vec3], moving: &[Motion], weight: &[f64], params: &SphereParams, turns: &mut Vec<f64>, work: &mut SolveWork) -> f64 {
        let SolveWork { normals, errors: holds, matrix, .. } = work;
        set(normals, stored.iter().copied().map(direction));
        let fall = |m: usize| if weight[m] > 0.0 { params.gravity.map(f64::from) } else { [0.0; 3] };
        let speed = |(l, s): (&Joined, &Vec3)| {
            let (v, w) = (moving[l.a].velocity, moving[l.b].velocity);
            length([0, 1, 2].map(|k| v[k] - w[k])) / length(*s).max(1.0)
        };
        set(turns, self.links.iter().zip(stored).map(speed));
        // What each link has to hold: the pull of gravity and the turning.
        let hold = |i: usize| {
            let (l, n) = (&self.links[i], normals[i]);
            let (a, b) = (fall(l.a), fall(l.b));
            (0..3).map(|k| n[k] * (a[k] - b[k])).sum::<f64>() + turns[i] * turns[i] * length(stored[i])
        };
        set(holds, (0..stored.len()).map(hold));
        self.matrix.pulls(normals, holds, weight, matrix);
        let tensions = &matrix.pull;
        (0..stored.len())
            .map(|i| {
                let l = &self.links[i];
                let swing = 2.0 * tensions[i].abs() * (weight[l.a] + weight[l.b]) / length(stored[i]).max(1.0);
                turns[i].max(swing.sqrt())
            })
            .fold(0.0, f64::max)
    }

    /// Move the members from their free places so that every link has its
    /// length. False if `FIT_ROUNDS` rounds are not enough: `places` are the
    /// closest found. Links pull along their direction before the step, or
    /// the one at its end.
    fn fit(&self, given: Fit, by_end: bool, places: &mut Vec<Vec3>, work: &mut SolveWork) -> bool {
        let Fit { free, weight, stored, before, lengths } = given;
        set(places, free.iter().copied());
        for _ in 0..FIT_ROUNDS {
            let ask = |i: usize, l: &Joined| {
                let end = apart(stored[i], places[l.a], places[l.b]);
                pull(if by_end { end } else { before[i] }, lengths[i], end)
            };
            if self.links.iter().enumerate().all(|(i, l)| ask(i, l).1.abs() < 1e-5) {
                return true;
            }
            self.solve(weight, work, ask);
            for (place, push) in places.iter_mut().zip(&work.moved) {
                *place = [0, 1, 2].map(|k| place[k] + push[k]);
            }
        }
        false
    }

    /// What puts every link back to its length at the start, and keeps it
    /// from changing until the end. Leaves it in `work.pushes`.
    fn pulls(&self, bodies: &[Body], before: &[PassState], work: &mut GroupWork) {
        let GroupWork { pushes, weight, even, solve, .. } = work;
        let count = self.members.len();
        let state = |m: usize| &before[self.members[m] as usize];
        let is_free = |m: usize| !self.body(bodies, m).asleep || state(m).struck;
        let pushes = filled(pushes, count, LinkPush::default());
        if !(0..count).any(is_free) {
            return;
        }
        // One of a link's end `a` minus that of its end `b`.
        let by = |l: &Joined, what: fn(&PassState) -> Fixed3| sub(what(state(l.a)), what(state(l.b)));
        set(weight, (0..count).map(|m| ease(self.body(bodies, m), is_free(m))));
        // Places are put right as if all weighed the same: to make up for one
        // rounded unit in the length of a straight chain, moving the heavy
        // ball at its end by that unit is better than bending the chain,
        // although the true masses would have it so.
        set(even, weight.iter().map(|&w| if w > 0.0 { 1.0 } else { 0.0 }));
        let start_of = |l: &Joined| {
            let (stored, shift) = (self.start_offset(bodies, l), units(by(l, |s| s.shift)));
            [0, 1, 2].map(|k| stored[k] + shift[k])
        };
        self.solve(even, solve, |_, l| {
            let start = start_of(l);
            (direction(start), length(start) - l.length)
        });
        pushes.iter_mut().zip(&solve.moved).for_each(|(push, &start)| push.start = fixed(start));
        self.solve(even, solve, |_, l| {
            let (start, by) = (start_of(l), units(sub(by(l, |s| s.end), by(l, |s| s.shift))));
            let end = [0, 1, 2].map(|k| start[k] + by[k]);
            pull(end, length(start), end)
        });
        pushes.iter_mut().zip(&solve.moved).for_each(|(push, &end)| push.end = fixed(end));
        // The velocities fit the links (see `free_motion`) until contacts
        // change them; the links take back what changed along them.
        self.solve(weight, solve, |_, l| {
            let path = sub(from_units(self.body(bodies, l.a).disp), from_units(self.body(bodies, l.b).disp));
            let (stored, path) = (self.start_offset(bodies, l), units(path));
            let n = direction([0, 1, 2].map(|k| stored[k] + path[k]));
            let free = sub(self.body(bodies, l.a).off, self.body(bodies, l.b).off);
            let changed = units(sub(by(l, |s| s.off), free));
            (n, n[0] * changed[0] + n[1] * changed[1] + n[2] * changed[2])
        });
        pushes.iter_mut().zip(&solve.moved).for_each(|(push, &off)| push.off = fixed(off));
    }
}

/// What `Group::fit` starts from: per member its free place and how easily
/// it moves, per link its offset at the start of the tick and of the step,
/// and its length.
#[derive(Clone, Copy)]
struct Fit<'a> {
    free: &'a [Vec3],
    weight: &'a [f64],
    stored: &'a [Vec3],
    before: &'a [Vec3],
    lengths: &'a [f64],
}

/// Offset between a link's ends that were `stored` apart and moved by `a`
/// and `b`.
fn apart(stored: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|k| stored[k] + a[k] - b[k])
}

/// How easily a body moves: one over its mass.
fn ease(body: &Body, free: bool) -> f64 {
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
