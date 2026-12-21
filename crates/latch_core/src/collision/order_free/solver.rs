//! Passes over all bodies, each reading only the pass before it.

use super::body::Body;
use super::fixed::{add, from_units, remainder, round_to_units, split, sub, to_f32, to_fixed, Fixed3};
use super::light_body::{is_light_for, Heavier, Light, Press};
use super::link_groups::LinkGroups;
use super::pair_push::{together, PairState, Side, Wish};
use super::relations::{reach, Relations};
use super::wake::Wake;
use crate::collision::grain_envelope::keep_in_envelope;
use crate::collision::region_solve::contact_model;
use crate::collision::rest_state::next_rest;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::vec3::{self, dot};
use crate::collision::Remainder;
use crate::collision::{Alternates, GrainMotion, SphereParams};
use rayon::prelude::*;

/// How many relations are assumed to push a body in the first pass, when
/// none has been counted yet, if its neighbours are as big as itself. 2 is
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
    /// Velocity the impact estimate took out of `off` when it rounded
    /// towards zero. No pass reads it; `finish` adds it to what is stored.
    pub kept: Fixed3,
    /// The part of `off` that comes from contacts between light and heavy
    /// bodies. It is worked out anew in every pass (see `light_body`).
    pressed: Fixed3,
    /// The part of `pressed` that comes from heavier bodies.
    by_heavier: Fixed3,
    /// A contact moved the start.
    lifted: bool,
    /// Most contacts that pushed the end and the momentum in one pass so far.
    pub end_pushes: u32,
    pub off_pushes: u32,
    /// Touched something in some pass.
    pub(super) touched: bool,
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
    pub alt: Alternates,
}

/// Run `passes` passes. After pass `k` a body's state depends on the bodies
/// at most `k` relations away from the initial impact estimates. A linked group counts
/// as one body.
pub(crate) fn solve(scene: Scene, passes: usize, impact_reach: usize) -> Solved {
    let Scene { bodies, links, params, .. } = scene;
    let model = contact_model(params);
    let mut before: Vec<PassState> =
        bodies.par_iter().map(|b| PassState { end: from_units(b.disp), off: b.off, ..PassState::default() }).collect();
    let mut after = before.clone();
    // One entry per body and relation, if any pair is unequal enough.
    let unequal = |i: usize| scene.relations.of(i).iter().any(|&j| is_light_for(&bodies[i], &bodies[j as usize]));
    let entries = if (0..bodies.len()).into_par_iter().any(unequal) { scene.relations.first(bodies.len()) } else { 0 };
    if (entries > 0 || scene.alt.estimate_follows > 0) && impact_reach > 0 {
        super::impact::seed(scene, &mut before, impact_reach);
    }
    let mut presses_before = vec![Press::default(); entries];
    let mut presses = presses_before.clone();
    for pass in 0..passes {
        let which = Pass { first: pass == 0, last: pass + 1 == passes };
        let read = Before { states: &before, presses: &presses_before };
        let relax_all = |(task, (states, presses)): (usize, (&mut [PassState], &mut [Press]))| {
            let first = task * TASK;
            let mut rest = presses;
            let mut wishes = Wishes::default();
            for (i, state) in (first..).zip(states) {
                let count = if entries > 0 { scene.relations.of(i).len() } else { 0 };
                let (own, tail) = std::mem::take(&mut rest).split_at_mut(count);
                rest = tail;
                *state = relax(i, scene, read, &model, which, own, &mut wishes);
            }
        };
        tasks(&mut after, &mut presses, scene.relations).into_par_iter().enumerate().for_each(relax_all);
        std::mem::swap(&mut presses_before, &mut presses);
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

/// The bodies in groups of `TASK`, each with the entries of its relations
/// (none if there are none at all).
fn tasks<'a>(states: &'a mut [PassState], presses: &'a mut [Press], relations: &Relations) -> Vec<(&'a mut [PassState], &'a mut [Press])> {
    let (mut rest, mut first) = (presses, 0);
    states
        .chunks_mut(TASK)
        .map(|states| {
            let end = first + states.len();
            let count = if rest.is_empty() { 0 } else { relations.first(end) - relations.first(first) };
            let (own, tail) = std::mem::take(&mut rest).split_at_mut(count);
            (rest, first) = (tail, end);
            (states, own)
        })
        .collect()
}

/// Where a body's relations want its start and its end; kept only to spare
/// the allocations.
#[derive(Default)]
struct Wishes<'a> {
    heavier: Vec<Heavier<'a>>,
    contacts: super::light_body::Contacts,
    starts: Vec<Wish>,
    ends: Vec<Wish>,
}

/// What the previous pass left behind.
#[derive(Clone, Copy)]
struct Before<'a> {
    states: &'a [PassState],
    presses: &'a [Press],
}

#[derive(Clone, Copy)]
struct Pass {
    first: bool,
    last: bool,
}

/// Body `i` after this pass: every push on it, computed from the previous
/// pass and summed as integers, then kept near its path and in the walls.
/// `press`: what it leaves for its heavier neighbours.
fn relax<'a>(i: usize, scene: Scene<'a>, before: Before<'a>, model: &ContactModel, pass: Pass, press: &mut [Press], wishes: &mut Wishes<'a>) -> PassState {
    let Scene { bodies, relations, params, .. } = scene;
    let (body, me) = (&bodies[i], before.states[i]);
    let related = relations.of(i);
    press.fill(Press::default());
    if body.immovable || related.is_empty() {
        return me;
    }
    let entry = relations.first(i);
    let mut struck = me.struck;
    let mut until = 1.0_f32;
    let sleeps = body.asleep && !me.struck;
    let passes_on = scene.alt.sleepers_pass > 0;
    let (mut end, mut off, mut pressed) = (me.end, sub(me.off, me.pressed), Fixed3::default());
    let mut by_heavier = Fixed3::default();
    let (mut end_pushes, mut off_pushes, mut touched) = (0, 0, me.touched);
    let Wishes { starts, ends, heavier, contacts } = wishes;
    starts.clear();
    ends.clear();
    heavier.clear();
    for (k, &j) in related.iter().enumerate() {
        let (other, it) = (&bodies[j as usize], &before.states[j as usize]);
        let other_sleeps = other.asleep && !it.struck;
        // Two bodies that stay put have nothing to settle, unless one of
        // them was handed a push that it now passes on.
        if sleeps && (other_sleeps || other.is_still()) && !(passes_on && (me.off != [0; 3] || it.off != [0; 3])) {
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
        // A push too slow to wake a sleeper moves neither body's place, but
        // with `sleepers_pass` its momentum is shared out as between any two.
        let mut leans = false;
        if sleeps || other_sleeps {
            let strikes = pair.strikes(params.sleep.wake_speed as f32);
            if sleeps && !strikes {
                if !passes_on {
                    continue;
                }
                leans = true;
            }
            pair.me.fixed = false;
            pair.other.fixed = other.immovable || (other_sleeps && !strikes);
            struck |= sleeps && strikes;
        }
        let place = if leans { Default::default() } else { pair.places(model, pass.last) };
        if passes_on {
            pair.other.fixed = other.immovable;
        }
        // What a sleeper that stays asleep takes of this body's momentum.
        let mut takes = 1.0;
        if scene.alt.sleepers_keep && pair.other.fixed && !other.immovable {
            takes = pair.normal_by_momentum().map_or(1.0, |n| pair.height(model, n).max(0.0));
        }
        // A correction across the free path can run out of room in
        // the envelope. Shorten travel along the path until the normal
        // error fits well inside the margin. Later passes can then
        // finish the correction. Reserve the final pass for friction.
        if !pass.last {
            if let Some((time, error)) = place.contact {
                let margin = params.contact_margin.max(0) as f32;
                if error > margin {
                    let remaining = 0.5 * margin / error;
                    until = until.min(time + (1. - time) * remaining);
                }
            }
        }
        starts.extend(place.start);
        ends.extend(place.end);
        end = add(end, place.rub);
        end_pushes += u32::from(place.end.is_some());
        touched |= place.touches;
        let light = is_light_for(body, other);
        if light || (is_light_for(other, body) && !pair.other.fixed) {
            // The lighter one works out the push, the heavier one takes it a
            // pass later. (One that sleeps works out nothing.)
            if light {
                heavier.push(Heavier { entry: k, body: other, state: it, pair, takes });
            } else {
                let theirs = before.presses[relations.mirror(entry + k)];
                pressed = add(pressed, theirs.push);
                off_pushes += u32::from(theirs.pushes());
                touched |= theirs.pushes();
            }
            if pass.last {
                off = add(off, pair.momentum_rub(model));
            }
            continue;
        }
        let mut push = pair.momentum(model, pass.last);
        if takes < 1.0 {
            push.off = to_fixed(to_f32(push.off).map(|v| v * takes));
            push.pushes &= takes > 0.0;
        }
        off = add(off, push.off);
        off_pushes += u32::from(push.pushes);
        touched |= push.touches;
    }
    if sleeps && !struck && !passes_on {
        return me;
    }
    if !heavier.is_empty() {
        let pressed_before = &before.presses[entry..entry + related.len()];
        if pass.last {
            // No pass is left in which the heavier ones could take a new
            // push, so the last one stays.
            heavier.iter().for_each(|h| press[h.entry] = pressed_before[h.entry]);
            by_heavier = me.by_heavier;
        } else {
            let light = Light { body, state: &me, free: add(off, pressed), pressed: pressed_before };
            by_heavier = light.press(heavier, press, model, contacts);
        }
        off_pushes += u32::from(by_heavier != Fixed3::default());
        pressed = add(pressed, by_heavier);
    }
    if sleeps && !struck {
        // Still asleep: only the momentum it was handed changes.
        let pushed = PassState { off: add(off, pressed), pressed, by_heavier, off_pushes: off_pushes.max(me.off_pushes), ..me };
        return confine(body, pushed, params, model);
    }
    if until < 1. {
        end = add(me.shift, to_fixed(vec3::scale(to_f32(sub(me.end, me.shift)), until)));
        ends.clear();
    }
    let by = together(starts);
    let moved = PassState {
        shift: add(me.shift, by),
        end: add(end, add(by, together(ends))),
        off: add(off, pressed),
        pressed,
        by_heavier,
        lifted: me.lifted || !starts.is_empty(),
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
    let stop = |off: Fixed3| sub(inside_walls(body, add(shift, off)), shift);
    let own = stop(sub(state.off, state.pressed));
    let off = stop(add(own, state.pressed));
    let half_fall = -0.5 * dot(params.gravity.map(f32::from), model.up);
    let lifted = |from: Fixed3| dot(to_f32(sub(end, from)), model.up);
    PassState {
        shift,
        end,
        off,
        pressed: sub(off, own),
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
    /// Body `i` at the end of the tick. A dormant body woken here stays
    /// where it is until the next tick.
    pub fn finish(&self, i: usize, scene: Scene, woken: Wake) -> GrainMotion {
        let Scene { bodies, params, .. } = scene;
        let (body, state) = (&bodies[i], &self.last[i]);
        if body.asleep && !state.struck {
            // What it was handed without being struck wakes it if it is
            // enough to move by; it starts moving next tick.
            let wakes = i64::from(scene.alt.sleepers_pass) << 8;
            if wakes > 0 && largest(state.off) >= wakes {
                let stored = state.off.map(split);
                return GrainMotion { pos: body.motion.pos, vel: stored.map(|s| s.0), rest: 0, frac: stored.map(|s| s.1) };
            }
            let rest = woken.rest(body.motion.rest);
            return GrainMotion { pos: body.motion.pos, vel: [0; 3], rest, frac: [0; 3] };
        }
        let moved = state.end;
        let pos = [0, 1, 2].map(|a| {
            let end = i64::from(body.motion.pos[a]) + round_to_units(moved[a]);
            end.max(i64::from(body.walls.min[a])).min(i64::from(body.walls.max[a])) as i32
        });
        if body.immovable {
            return GrainMotion { pos, ..body.motion };
        }
        // A strike resets this body's counter. It need not have
        // pulled a support out from under anything above it.
        let damping = if state.touched { params.linear_damping } else { 1.0 };
        // Only contacts lift a body out of something it stands on.
        let shift = if state.lifted { to_f32(state.shift) } else { [0.0; 3] };
        let carried = carried_velocity(shift, to_f32(state.off), params);
        // What the last tick could not store and what the impact estimate
        // set aside in this one are velocity like the rest: damped with it,
        // added before rounding, and the new left-over stored. Per body and
        // in whole 1/256 units, so no order or region split changes it.
        let keeps = match scene.alt.remainder {
            Remainder::Always => true,
            Remainder::InContact => state.touched,
            Remainder::Never => false,
        };
        let left = [0, 1, 2].map(|a| if keeps { remainder(body.motion.vel[a], body.motion.frac[a]) + state.kept[a] } else { 0 });
        let left = if damping == 1.0 { left } else { to_fixed(to_f32(left).map(|v| v * damping)) };
        let total = add(to_fixed(carried.map(|v| v * damping)), left);
        let cut = i64::from(scene.alt.cut_off) << 8;
        let stops = largest(total) < cut && (scene.alt.cut_off_in_contact || !state.touched);
        let stored = total.map(|v| match (stops, keeps) {
            (true, _) => (0, 0),
            (false, true) => split(v),
            (false, false) => (split(v).0, 0),
        });
        let rest = if state.struck { 0 } else { next_rest(body.motion.rest, self.is_at_rest(i, moved, scene), &params.sleep) };
        // A linked group falls asleep as a whole (see `LinkGroups::build`).
        if params.sleep.ticks > 0 && rest >= params.sleep.ticks && !state.struck && !body.linked {
            return GrainMotion { pos, vel: [0; 3], rest, frac: [0; 3] };
        }
        GrainMotion { pos, vel: stored.map(|s| s.0), rest, frac: stored.map(|s| s.1) }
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
            let start = start_offset(body, other);
            let end = add(start, moved);
            let gap = to_f32(sub(end, it.end));
            let minimum = reach(body, other) - most_at_rest(body, other, params);
            if dot(gap, gap).sqrt() < minimum {
                return false;
            }
            if body.motion.rest.saturating_add(1) < sleep.ticks {
                return true;
            }
            // Both bodies can fall asleep on this pass. We cannot read
            // the other's last step. Give each half the remaining room
            // along the old normal, using the actual whole-unit step.
            let apart = to_f32(start);
            let distance = dot(apart, apart).sqrt();
            let step = moved.map(|v| round_to_units(v) as f32);
            let room = distance - minimum;
            let closing = -dot(step, apart);
            if sleep.rest_overlap == 0 {
                // Exact contact is allowed even with no overlap budget.
                room >= 0.0 && 2.0 * closing <= distance * room
            } else {
                room > 0.0 && 2.0 * closing < distance * room
            }
        })
    }

    /// Leave one hop to tell a sleeper if its support moved away.
    pub fn step_before_last(&self, i: usize) -> [f32; 3] {
        self.before_last[i].end.map(|v| round_to_units(v) as f32)
    }
}

/// How far two bodies may overlap and still count as at rest.
pub(crate) fn most_at_rest(a: &Body, b: &Body, params: &SphereParams) -> f32 {
    // `rest_overlap` is meant for spheres of `params.diameter`.
    let smaller = a.diameter.min(b.diameter).min(params.diameter) as f32 / params.diameter as f32;
    params.sleep.rest_overlap as f32 * smaller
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{BoxWalls, SleepParams, SphereBody};

    #[test]
    fn two_bodies_cannot_spend_the_same_room_when_going_to_sleep() {
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: 0.9,
            tangent_friction: 0.2,
            sleep: SleepParams::for_diameter(2_000),
        };
        let body = |key, x| {
            let motion = GrainMotion { pos: [x, 0, 0], vel: [0; 3], rest: params.sleep.ticks - 1, frac: [0; 3] };
            Body::new(key, motion, SphereBody { diameter: 2_000, mass: 1 }, false, &params)
        };
        let bodies = [body(1, 0), body(2, 1_903)];
        let links = LinkGroups::default();
        let relations = Relations::find(&bodies, &links, 500);
        let scene = Scene { bodies: &bodies, links: &links, relations: &relations, params: &params, alt: Alternates::default() };
        let mut state = Solved { last: vec![PassState::default(); 2], before_last: vec![PassState::default(); 2] };
        // Three units to spare. Both see a stationary neighbour in the
        // previous pass. Rounding 1.5 units inward twice costs four.
        for (step, sleeps) in [(1.5, false), (1.0, true)] {
            for (i, direction) in [1.0, -1.0].into_iter().enumerate() {
                state.last[i].end = to_fixed([direction * step, 0.0, 0.0]);
                assert_eq!(state.finish(i, scene, Wake::None).rest == params.sleep.ticks, sleeps);
            }
        }
    }

    fn alone(motion: GrainMotion, params: &SphereParams, off: [f32; 3], kept: [f32; 3]) -> GrainMotion {
        let bodies = [Body::new(1, motion, SphereBody { diameter: 2_000, mass: 1 }, false, params)];
        let links = LinkGroups::default();
        let relations = Relations::find(&bodies, &links, 500);
        let scene = Scene { bodies: &bodies, links: &links, relations: &relations, params, alt: Alternates::default() };
        let last = PassState { end: to_fixed(off), off: to_fixed(off), kept: to_fixed(kept), touched: true, ..PassState::default() };
        Solved { last: vec![last], before_last: vec![PassState::default()] }.finish(0, scene, Wake::None)
    }

    fn space(linear_damping: f32, sleep: SleepParams) -> SphereParams {
        SphereParams { diameter: 2_000, walls: BoxWalls::OPEN, gravity: [0; 3], contact_margin: 500, linear_damping, tangent_friction: 0.0, sleep }
    }

    #[test]
    fn gains_below_half_a_unit_add_up_over_ticks() {
        let params = space(1.0, SleepParams::OFF);
        let mut motion = GrainMotion::default();
        let mut speeds = Vec::new();
        for _ in 0..8 {
            // Each tick the passes leave its whole velocity plus 5/16 and
            // the estimate set 1/16 aside, towards -z as towards +x.
            let off = [f32::from(motion.vel[0]) + 0.3125, 0.0, f32::from(motion.vel[2]) - 0.3125];
            motion = alone(motion, &params, off, [0.0625, 0.0, -0.0625]);
            speeds.push(motion.vel[0]);
            assert_eq!(motion.vel[2], -motion.vel[0]);
            assert_eq!(motion.exact_velocity()[2], -motion.exact_velocity()[0]);
        }
        // 3/8 a tick: 0.375, 0.75, 1.125, 1.5, 1.875, 2.25, 2.625, 3.
        assert_eq!(speeds, [0, 1, 1, 2, 2, 2, 3, 3]);
        assert_eq!(motion.exact_velocity(), [768, 0, -768]);
    }

    #[test]
    fn damping_slows_the_remainder_too() {
        let params = space(0.5, SleepParams::OFF);
        let motion = GrainMotion { vel: [1, 0, 0], frac: [64, 0, 0], ..GrainMotion::default() };
        // (1 + 1/4 + 1/4 set aside) halved.
        assert_eq!(alone(motion, &params, [1.0, 0.0, 0.0], [0.25, 0.0, 0.0]).exact_velocity(), [192, 0, 0]);
    }

    #[test]
    fn a_body_that_falls_asleep_or_sleeps_keeps_no_remainder() {
        let params = space(1.0, SleepParams::for_diameter(2_000));
        let dozing = GrainMotion { rest: params.sleep.ticks - 1, frac: [100, -128, 7], ..GrainMotion::default() };
        let slept = alone(dozing, &params, [0.0; 3], [0.25, 0.0, 0.0]);
        assert_eq!((slept.rest, slept.vel, slept.frac), (params.sleep.ticks, [0; 3], [0; 3]));
        let asleep = GrainMotion { frac: [100, -128, 7], ..slept };
        assert_eq!(alone(asleep, &params, [0.0; 3], [0.25, 0.0, 0.0]), slept);
    }
}
