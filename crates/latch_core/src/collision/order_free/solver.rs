//! Passes over all bodies, each reading only the pass before it.

use super::body::Body;
use super::fixed::{add, from_units, round_to_units, sub, to_f32, to_fixed, Fixed3};
use super::link_groups::LinkGroups;
use super::pair_push::{PairState, Side};
use super::relations::{reach, Relations};
use crate::collision::grain_envelope::keep_in_envelope;
use crate::collision::region_solve::contact_model;
use crate::collision::rest_state::next_rest;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::vec3::{self, dot};
use crate::collision::{GrainMotion, SphereParams, REST_WOKEN};
use rayon::prelude::*;

/// How many relations are assumed to push a body in the first pass, when
/// none has been counted yet, if its neighbours are as big as itself. With
/// 1, a grain resting on three others is pushed up three times too far;
/// pushes are never taken back, so it rattles and does not fall asleep. 2 is
/// exact for a queue and settles piles.
const FIRST_GUESS: f32 = 2.0;

/// Bodies per parallel task (only scheduling, never the result).
const TASK: usize = 512;

/// What one pass leaves behind for one body, as offsets from its stored start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PassState {
    /// Moves the start out of overlaps it began the tick with.
    pub shift: Fixed3,
    /// Where the body ends the tick, from its stored start. Stays near the
    /// path its relations were searched for.
    pub end: Fixed3,
    /// Displacement over the tick from the shifted start as its momentum
    /// wants it: this becomes its velocity.
    pub off: Fixed3,
    /// Most contacts that pushed each of the three above in one pass so far.
    pub start_pushes: u32,
    pub end_pushes: u32,
    pub off_pushes: u32,
    /// Touched something in some pass.
    touched: bool,
    /// A body that began the tick asleep was struck, and moves.
    pub struck: bool,
    /// Something kept the body from falling freely in this pass.
    held: bool,
    /// The body's end is held up more than its momentum.
    stopped: bool,
}

/// The state after the last pass and after the one before it.
pub(crate) struct Solved {
    pub last: Vec<PassState>,
    pub before_last: Vec<PassState>,
}

/// The tick's bodies and what connects them.
#[derive(Clone, Copy)]
pub(crate) struct Scene<'a> {
    pub bodies: &'a [Body],
    pub relations: &'a Relations,
    pub links: &'a LinkGroups,
    pub params: &'a SphereParams,
}

/// Run `passes` passes. After pass `k` a body's state depends on the bodies
/// at most `k` relations away, and on nothing else. A linked group counts
/// as one body.
pub(crate) fn solve(scene: Scene, passes: usize) -> Solved {
    let Scene { bodies, links, params, .. } = scene;
    let model = contact_model(params);
    let mut before: Vec<PassState> =
        bodies.par_iter().map(|b| PassState { end: from_units(b.disp), off: b.off, ..PassState::default() }).collect();
    let mut after = before.clone();
    for pass in 0..passes {
        let which = Pass { first: pass == 0, last: pass + 1 == passes };
        let read = &before;
        after.par_iter_mut().enumerate().with_min_len(TASK).for_each(|(i, state)| {
            *state = relax(i, scene, read, &model, which);
        });
        // Links come last, so contacts never leave a chain stretched. A
        // group is solved as if it were one body: its members' neighbours
        // were read before this pass, so nothing travels farther.
        for (i, pull) in links.pulls(bodies, &after) {
            let state = &mut after[i as usize];
            let moved = PassState {
                shift: add(state.shift, pull.start),
                end: add(state.end, add(pull.start, pull.end)),
                off: add(state.off, pull.off),
                ..*state
            };
            *state = confine(&bodies[i as usize], moved, params, &model);
        }
        std::mem::swap(&mut before, &mut after);
    }
    Solved { last: before, before_last: after }
}

#[derive(Clone, Copy)]
struct Pass {
    first: bool,
    last: bool,
}

/// Body `i` after this pass: every push on it, computed from the previous
/// pass and summed as integers, then kept near its path and in the walls.
fn relax(i: usize, scene: Scene, before: &[PassState], model: &ContactModel, pass: Pass) -> PassState {
    let Scene { bodies, relations, params, .. } = scene;
    let (body, me) = (&bodies[i], before[i]);
    let related = relations.of(i);
    if body.immovable || related.is_empty() {
        return me;
    }
    let mut struck = me.struck;
    let sleeps = body.asleep && !me.struck;
    let (mut shift, mut end, mut off) = (me.shift, me.end, me.off);
    let (mut start_pushes, mut end_pushes, mut off_pushes, mut touched) = (0, 0, 0, me.touched);
    for &j in related {
        let (other, it) = (&bodies[j as usize], &before[j as usize]);
        let other_sleeps = other.asleep && !it.struck;
        if sleeps && (other_sleeps || other.is_still()) {
            continue;
        }
        let mut pair = PairState {
            me: side(body, &me, other, pass),
            other: side(other, it, body, pass),
            reach: reach(body, other),
            start: to_f32(sub(add(start_offset(body, other), me.shift), it.shift)),
            end: to_f32(sub(sub(me.end, me.shift), sub(it.end, it.shift))),
            off: to_f32(sub(me.off, it.off)),
        };
        // A sleeping body does not yield to what merely leans on it, but a
        // hit moves it at once: otherwise a pebble would stop a truck.
        if sleeps || other_sleeps {
            let strikes = pair.strikes(params.sleep.wake_speed as f32);
            if sleeps && !strikes {
                continue;
            }
            pair.me.fixed = false;
            pair.other.fixed = other.immovable || (other_sleeps && !strikes);
            struck |= sleeps;
        }
        let push = pair.solve(model, pass.last);
        shift = add(shift, push.start);
        end = add(end, add(push.start, push.end));
        off = add(off, push.off);
        start_pushes += u32::from(push.pushes_start);
        end_pushes += u32::from(push.pushes_end);
        off_pushes += u32::from(push.pushes_off);
        touched |= push.touches;
    }
    if sleeps && !struck {
        return me;
    }
    let moved = PassState {
        shift,
        end,
        off,
        start_pushes: start_pushes.max(me.start_pushes),
        end_pushes: end_pushes.max(me.end_pushes),
        off_pushes: off_pushes.max(me.off_pushes),
        touched,
        struck,
        ..me
    };
    confine(body, moved, params, model)
}

/// `state`, kept near the body's path and inside the walls.
fn confine(body: &Body, state: PassState, params: &SphereParams, model: &ContactModel) -> PassState {
    let envelope = params.contact_margin as f32 * 0.5;
    let shift = inside_walls(body, near_path(state.shift, [0.0; 3], envelope));
    let end = inside_walls(body, near_path(state.end, body.disp.map(|v| v as f32), envelope));
    // Walls stop the momentum too; the envelope does not.
    let off = sub(inside_walls(body, add(shift, state.off)), shift);
    let half_fall = -0.5 * dot(params.gravity.map(f32::from), model.up);
    let lifted = |from: Fixed3| dot(to_f32(sub(end, from)), model.up);
    PassState {
        shift,
        end,
        off,
        held: half_fall > 0.0 && lifted(from_units(body.disp)) >= half_fall,
        stopped: half_fall > 0.0 && lifted(add(shift, off)) >= half_fall,
        ..state
    }
}

/// What a relation needs to know of one of its bodies.
fn side(body: &Body, state: &PassState, other: &Body, pass: Pass) -> Side {
    let pushes = |counted: u32| {
        // How many neighbours of the other's size fit around this body.
        let around = (body.diameter as f32 + other.diameter as f32) / (2.0 * other.diameter as f32);
        if pass.first { (FIRST_GUESS * around * around).max(FIRST_GUESS) } else { (counted as f32).max(1.0) }
    };
    Side {
        key: body.key,
        mass: body.mass,
        fixed: body.immovable || (body.asleep && !state.struck),
        held: state.held || body.supported || body.is_still(),
        stopped: state.stopped,
        start_pushes: pushes(state.start_pushes),
        end_pushes: pushes(state.end_pushes),
        off_pushes: pushes(state.off_pushes),
    }
}

fn start_offset(a: &Body, b: &Body) -> Fixed3 {
    [0, 1, 2].map(|k| (i64::from(a.motion.pos[k]) - i64::from(b.motion.pos[k])) << 8)
}

/// Keep the point at `offset` from a body's start within `envelope` of its
/// path `0..disp`: pairs that were not found related cannot touch then.
fn near_path(offset: Fixed3, disp: [f32; 3], envelope: f32) -> Fixed3 {
    let wanted = to_f32(offset);
    let kept = keep_in_envelope(wanted, disp, envelope);
    if kept == wanted { offset } else { to_fixed(kept) }
}

/// Keep the point at `offset` from the body's start inside the walls. The
/// path lies inside them (see `Body::new`), so this never takes a point
/// farther from the path.
fn inside_walls(body: &Body, offset: Fixed3) -> Fixed3 {
    [0, 1, 2].map(|a| {
        let start = i64::from(body.motion.pos[a]);
        let (lo, hi) = (i64::from(body.walls.min[a]) - start, i64::from(body.walls.max[a]) - start);
        offset[a].max(lo << 8).min(hi << 8)
    })
}

impl Solved {
    /// Body `i` at the end of the tick. `woken`: a sleeping body that wakes
    /// next tick (it stays where it is this tick).
    pub fn finish(&self, i: usize, scene: Scene, woken: bool) -> GrainMotion {
        let Scene { bodies, params, .. } = scene;
        let (body, state) = (&bodies[i], &self.last[i]);
        if body.asleep && !state.struck {
            let rest = if woken { REST_WOKEN } else { body.motion.rest };
            return GrainMotion { pos: body.motion.pos, vel: [0; 3], rest };
        }
        let moved = state.end;
        let pos = [0, 1, 2].map(|a| {
            let end = i64::from(body.motion.pos[a]) + round_to_units(moved[a]);
            end.max(i64::from(body.walls.min[a])).min(i64::from(body.walls.max[a])) as i32
        });
        if body.immovable {
            return GrainMotion { pos, ..body.motion };
        }
        // Struck: awake from here on, and so is what rests on it.
        let rest = if state.struck { REST_WOKEN } else { next_rest(body.motion.rest, self.is_at_rest(i, moved, scene), &params.sleep) };
        // A linked group falls asleep as a whole (see `LinkGroups::build`).
        if params.sleep.ticks > 0 && rest >= params.sleep.ticks && !state.struck && !body.linked {
            return GrainMotion { pos, vel: [0; 3], rest };
        }
        let damping = if state.touched { params.linear_damping } else { 1.0 };
        // Only contacts lift a body out of something it stands on.
        let shift = if state.start_pushes > 0 { to_f32(state.shift) } else { [0.0; 3] };
        let carried = carried_velocity(shift, to_f32(state.off), params);
        let vel = carried.map(|v| (v * damping).round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16);
        GrainMotion { pos, vel, rest }
    }

    /// The body moved little and ends overlapping nothing by much. Other
    /// bodies are taken from before the last pass: reading their last state
    /// would let influence travel one relation farther than the passes do.
    fn is_at_rest(&self, i: usize, moved: Fixed3, scene: Scene) -> bool {
        let Scene { bodies, relations, params, .. } = scene;
        let (body, sleep) = (&bodies[i], &params.sleep);
        if sleep.ticks == 0 || largest(moved) > i64::from(sleep.rest_speed) << 8 {
            return false;
        }
        relations.of(i).iter().all(|&j| {
            let (other, it) = (&bodies[j as usize], &self.before_last[j as usize]);
            let end = add(start_offset(body, other), moved);
            let gap = to_f32(sub(end, it.end));
            // `rest_overlap` is meant for spheres of `params.diameter`.
            let smaller = body.diameter.min(other.diameter).min(params.diameter) as f32 / params.diameter as f32;
            reach(body, other) - dot(gap, gap).sqrt() <= sleep.rest_overlap as f32 * smaller
        })
    }

    /// Body `i` moved enough to wake sleeping bodies it is related to (from
    /// before the last pass, for the same reason as above).
    pub fn disturbs(&self, i: usize, body: &Body, params: &SphereParams) -> bool {
        let state = &self.before_last[i];
        (!body.asleep || state.struck) && largest(state.end) > i64::from(params.sleep.wake_speed) << 8
    }
}

/// The velocity a body keeps: its displacement, without the moving out of
/// overlaps (so nothing pops apart), except that being lifted out of one
/// cancels up to one tick of gravity. High in a pile that lift is the only
/// sign of the floor that arrives within the tick; without it grains there
/// would gather speed while standing still.
///
/// Pushes on displacements come in equal and opposite pairs (except in
/// resting contacts with one body above the other, where the upper one takes
/// more), so hits keep the total momentum. The default solver's rule
/// (`velocity_from_motion`) takes the smaller of two motions per body, which
/// loses most of it within a second.
fn carried_velocity(shift: [f32; 3], off: [f32; 3], params: &SphereParams) -> [f32; 3] {
    let down = params.gravity.map(f32::from);
    let g_sq = dot(down, down);
    if g_sq == 0.0 {
        return off;
    }
    let lifted = (-dot(shift, down) / g_sq).clamp(0.0, 1.0);
    let falling = (dot(off, down) / g_sq).max(0.0);
    vec3::sub(off, vec3::scale(down, lifted.min(falling)))
}

fn largest(v: Fixed3) -> i64 {
    v.iter().map(|c| c.abs()).max().unwrap_or(0)
}
