//! Passes over all bodies, each reading only the pass before it.

use super::body::Body;
use super::fixed::{add, from_units, round_to_units, sub, to_f32, to_fixed, Fixed3};
use super::pair_push::PairState;
use super::relations::Relations;
use crate::collision::grain_envelope::keep_in_envelope;
use crate::collision::region_solve::contact_model;
use crate::collision::rest_state::next_rest;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::vec3::{self, dot};
use crate::collision::{BoxWalls, GrainMotion, SphereParams};
use rayon::prelude::*;

/// How many relations are assumed to push each body in the first pass, when
/// none has been counted yet. With 1, a grain resting on three others is
/// pushed up three times too far; pushes are never taken back, so it rattles
/// and does not fall asleep. 2 is exact for a queue and settles piles.
const FIRST_GUESS: u32 = 2;

/// Bodies per parallel task (only scheduling, never the result).
const TASK: usize = 512;

/// What one pass leaves behind for one body, as offsets from its stored start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PassState {
    /// Moves the start out of overlaps it began the tick with.
    pub shift: Fixed3,
    /// Displacement over the tick from the shifted start.
    pub off: Fixed3,
    /// Most relations that pushed the start, and the end, in one pass so far
    /// (`FIRST_GUESS` before the first pass).
    start_pushes: u32,
    end_pushes: u32,
    /// Touched something in some pass.
    touched: bool,
}

/// The state after the last pass and after the one before it.
pub(crate) struct Solved {
    pub last: Vec<PassState>,
    pub before_last: Vec<PassState>,
    /// What the last pass's envelope held back (kept as momentum).
    pub held_back: Vec<[f32; 3]>,
}

/// Run `passes` passes. After pass `k` a body's state depends on the bodies
/// at most `k` relations away, and on nothing else.
pub(crate) fn solve(bodies: &[Body], relations: &Relations, params: &SphereParams, passes: usize) -> Solved {
    let model = contact_model(params);
    let mut before: Vec<PassState> = bodies
        .par_iter()
        .map(|b| PassState {
            off: from_units(b.disp),
            start_pushes: FIRST_GUESS,
            end_pushes: FIRST_GUESS,
            ..PassState::default()
        })
        .collect();
    let mut after = before.clone();
    let mut held_back = vec![[0.0; 3]; bodies.len()];
    for pass in 0..passes {
        let which = Pass { first: pass == 0, last: pass + 1 == passes };
        let read = &before;
        after.par_iter_mut().zip(&mut held_back).enumerate().with_min_len(TASK).for_each(|(i, (state, held))| {
            (*state, *held) = relax(i, bodies, relations, read, params, &model, which);
        });
        std::mem::swap(&mut before, &mut after);
    }
    Solved { last: before, before_last: after, held_back }
}

#[derive(Clone, Copy)]
struct Pass {
    first: bool,
    last: bool,
}

/// Body `i` after this pass: every push on it, computed from the previous
/// pass and summed as integers, then kept near its path and in the walls.
fn relax(
    i: usize,
    bodies: &[Body],
    relations: &Relations,
    before: &[PassState],
    params: &SphereParams,
    model: &ContactModel,
    pass: Pass,
) -> (PassState, [f32; 3]) {
    let (body, me) = (&bodies[i], before[i]);
    let related = relations.of(i);
    if body.asleep || related.is_empty() {
        return (me, [0.0; 3]);
    }
    let (mut shift, mut off) = (me.shift, me.off);
    let (mut start_pushes, mut end_pushes, mut touched) = (0, 0, me.touched);
    for &j in related {
        let (other, it) = (&bodies[j as usize], &before[j as usize]);
        let pair = PairState {
            start: to_f32(sub(add(start_offset(body, other), me.shift), it.shift)),
            motion: to_f32(sub(me.off, it.off)),
            keys: (body.key, other.key),
            other_fixed: other.asleep,
            start_pushes: (me.start_pushes, it.start_pushes),
            end_pushes: (me.end_pushes, it.end_pushes),
        };
        let push = pair.solve(model, pass.last);
        shift = add(shift, push.start);
        off = add(off, push.end);
        start_pushes += u32::from(push.pushes_start);
        end_pushes += u32::from(push.pushes_end);
        touched |= push.touches;
    }
    let envelope = params.contact_margin as f32 * 0.5;
    let shift = keep(body, shift, [0.0; 3], envelope, &params.walls).0;
    let disp = body.disp.map(|v| v as f32);
    let (end, held_back) = keep(body, add(shift, off), disp, envelope, &params.walls);
    let state = PassState {
        shift,
        off: sub(end, shift),
        start_pushes: if pass.first { start_pushes } else { start_pushes.max(me.start_pushes) },
        end_pushes: if pass.first { end_pushes } else { end_pushes.max(me.end_pushes) },
        touched,
    };
    (state, held_back)
}

fn start_offset(a: &Body, b: &Body) -> Fixed3 {
    [0, 1, 2].map(|k| (i64::from(a.motion.pos[k]) - i64::from(b.motion.pos[k])) << 8)
}

/// Keep the point at `offset` from the body's start within `envelope` of its
/// path `0..disp` and inside the walls; also returns what the envelope took
/// away. The path lies inside the walls (see `Body::new`), so moving a point
/// into the walls never takes it farther from the path.
fn keep(body: &Body, offset: Fixed3, disp: [f32; 3], envelope: f32, walls: &BoxWalls) -> (Fixed3, [f32; 3]) {
    let wanted = to_f32(offset);
    let kept = keep_in_envelope(wanted, disp, envelope);
    let point = if kept == wanted { offset } else { to_fixed(kept) };
    let inside = [0, 1, 2].map(|a| {
        let start = i64::from(body.motion.pos[a]);
        let (lo, hi) = (i64::from(walls.min[a]) - start, i64::from(walls.max[a]) - start);
        point[a].max(lo << 8).min(hi << 8)
    });
    (inside, vec3::sub(wanted, kept))
}

impl Solved {
    /// Body `i` at the end of the tick. `woken`: a sleeping body that wakes
    /// next tick (it stays where it is this tick).
    pub fn finish(&self, i: usize, bodies: &[Body], relations: &Relations, params: &SphereParams, woken: bool) -> GrainMotion {
        let (body, state) = (&bodies[i], &self.last[i]);
        if body.asleep {
            let rest = if woken { crate::collision::REST_WOKEN } else { body.motion.rest };
            return GrainMotion { pos: body.motion.pos, vel: [0; 3], rest };
        }
        let moved = add(state.shift, state.off);
        let rest = next_rest(body.motion.rest, self.is_still(i, moved, bodies, relations, params), &params.sleep);
        let pos = [0, 1, 2].map(|a| {
            let end = i64::from(body.motion.pos[a]) + round_to_units(moved[a]);
            end.max(i64::from(params.walls.min[a])).min(i64::from(params.walls.max[a])) as i32
        });
        if params.sleep.ticks > 0 && rest >= params.sleep.ticks {
            return GrainMotion { pos, vel: [0; 3], rest };
        }
        let damping = if state.touched { params.linear_damping } else { 1.0 };
        let carried = vec3::add(carried_velocity(to_f32(state.shift), to_f32(state.off), params), self.held_back[i]);
        let vel = carried.map(|v| (v * damping).round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16);
        GrainMotion { pos, vel, rest }
    }

    /// The body moved little and ends overlapping nothing by much. Other
    /// bodies are taken from before the last pass: reading their last state
    /// would let influence travel one relation farther than the passes do.
    fn is_still(&self, i: usize, moved: Fixed3, bodies: &[Body], relations: &Relations, params: &SphereParams) -> bool {
        let sleep = &params.sleep;
        if sleep.ticks == 0 || largest(moved) > i64::from(sleep.rest_speed) << 8 {
            return false;
        }
        relations.of(i).iter().all(|&j| {
            let it = &self.before_last[j as usize];
            let end = add(start_offset(&bodies[i], &bodies[j as usize]), moved);
            let gap = to_f32(sub(end, add(it.shift, it.off)));
            params.diameter as f32 - dot(gap, gap).sqrt() <= sleep.rest_overlap as f32
        })
    }

    /// Body `i` moved enough to wake sleeping bodies it is related to (from
    /// before the last pass, for the same reason as above).
    pub fn disturbs(&self, i: usize, body: &Body, params: &SphereParams) -> bool {
        let state = &self.before_last[i];
        !body.asleep && largest(add(state.shift, state.off)) > i64::from(params.sleep.wake_speed) << 8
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
