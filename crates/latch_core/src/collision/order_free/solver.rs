//! Passes over all bodies, each reading only the pass before it.

use super::body::Body;
use super::fixed::{add, from_units, remainder, round_to_units, split, sub, to_f32, to_fixed, Fixed3};
use super::light_body::{is_light_for, Contacts, Heavier, Light, Press};
use super::link_groups::LinkGroups;
use super::memory::{unset, SolveMemory};
use super::pair_pass::{empty_presses, Found, PairTable, PassContext, PassMemory};
use super::pair_push::{first_pushes, together, PairState, Side, Wish};
use super::relations::{reach, Relations};
use super::wake::Wake;
use crate::collision::grain_envelope::keep_in_envelope;
use crate::collision::parts::{match_room, Scratch};
use crate::collision::region_solve::contact_model;
use crate::collision::rest_state::next_rest;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::vec3::{self, dot};
use crate::collision::{GrainMotion, SphereParams};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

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
    /// toward zero. No pass reads it; `finish` adds it to what is stored.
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
    pub(super) held: bool,
    /// The body's end is held up more than its momentum.
    pub(super) stopped: bool,
}

#[cfg(test)]
impl PassState {
    /// What a tick could never leave behind: read by mistake, it shows.
    pub const GARBAGE: Self = Self {
        shift: [77_777; 3],
        end: [-99_999; 3],
        off: [55_555; 3],
        kept: [22_222; 3],
        pressed: [33_333; 3],
        by_heavier: [-11_111; 3],
        lifted: true,
        end_pushes: 9,
        off_pushes: 7,
        touched: true,
        struck: true,
        held: true,
        stopped: true,
    };
}

/// The state after the last pass and after the one before it.
pub(crate) struct Solved<'m> {
    pub last: &'m [PassState],
    pub before_last: &'m [PassState],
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
/// at most `k` relations away from the initial impact estimates. A linked group counts
/// as one body.
///
/// The solve works in `memory`, whatever an earlier tick left there.
pub(crate) fn solve<'m>(scene: Scene, passes: usize, impact_reach: usize, memory: &'m mut SolveMemory) -> Solved<'m> {
    solve_by(scene, passes, impact_reach, Visits::Once, memory)
}

/// How a pass gets at a relation's pushes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visits {
    /// One visit per pair leaves both bodies their shares.
    Once,
    /// Each body works out the pair from its side, as it was done before.
    #[cfg(test)]
    FromEachSide,
}

fn solve_by<'m>(scene: Scene, passes: usize, impact_reach: usize, visits: Visits, memory: &'m mut SolveMemory) -> Solved<'m> {
    let Scene { bodies, links, params, .. } = scene;
    let model = contact_model(params);
    let SolveMemory { states: [before, after], impact, links: link_work, pass: PassMemory { pairs, found, presses }, wishes } = memory;
    let wishes = wishes.ready();
    // `after` is not set: every pass writes all of it before it is read.
    let (mut before, mut after) = (unset(before, bodies.len()), unset(after, bodies.len()));
    let start = |b: &Body| PassState { end: from_units(b.disp), off: b.off, ..PassState::default() };
    before.par_iter_mut().zip(bodies).with_min_len(TASK).for_each(|(state, b)| *state = start(b));
    if passes == 0 {
        after.copy_from_slice(before);
    }
    // One entry per body and relation, if any pair is unequal enough.
    let unequal = |i: usize| scene.relations.of(i).iter().any(|&j| is_light_for(&bodies[i], &bodies[j as usize]));
    let entries = if (0..bodies.len()).into_par_iter().any(unequal) { scene.relations.first(bodies.len()) } else { 0 };
    let seeded = entries > 0 && impact_reach > 0;
    if seeded {
        super::impact::seed(scene, before, impact_reach, impact);
    }
    // Whether some body is struck: before the passes only the impact
    // estimate says so; then the passes keep it up (any thread may be the
    // one that says so; it is one answer).
    let is_struck = |state: &PassState| state.struck;
    let mut any_struck = seeded && if bodies.len() <= 4 * TASK { before.iter().any(is_struck) } else { before.par_iter().with_min_len(4 * TASK).any(is_struck) };
    let once = passes > 0 && visits == Visits::Once;
    if once {
        pairs.build(scene, any_struck);
    } else {
        pairs.clear();
    }
    let (mut presses_before, mut presses) = empty_presses(presses, entries);
    for pass in 0..passes {
        // The first strike brings in the pairs of two sleepers.
        if once && any_struck && !pairs.has_sleepers() {
            pairs.build(scene, true);
        }
        let (pairs, found): (&PairTable, &mut Found) = (&*pairs, &mut *found);
        let which = Pass { first: pass == 0, last: pass + 1 == passes };
        let cx = PassContext {
            bodies,
            model: &model,
            wake_speed: params.sleep.wake_speed as f32,
            margin: params.contact_margin.max(0) as f32,
            first: which.first,
            last: which.last,
            any_struck,
        };
        let struck_now = AtomicBool::new(false);
        pairs.visit_all(before, &cx, found);
        let read = Before { states: before, presses: &presses_before[..], pairs, found: &*found, any_struck: cx.any_struck };
        let relax_all = |first: usize, states: &mut [PassState], presses: &mut [Press]| {
            wishes.with(|wishes| {
                let mut rest = presses;
                for (i, state) in (first..).zip(states) {
                    let count = if entries > 0 { scene.relations.of(i).len() } else { 0 };
                    let (own, tail) = std::mem::take(&mut rest).split_at_mut(count);
                    rest = tail;
                    *state = match visits {
                        Visits::Once => relax(i, scene, read, &model, which, own, wishes),
                        #[cfg(test)]
                        Visits::FromEachSide => relax_from_one_side(i, scene, read, &model, which, own, wishes),
                    };
                    if state.struck {
                        struck_now.store(true, Ordering::Relaxed);
                    }
                }
            });
        };
        each_task(0, after, &mut presses[..], scene.relations, &relax_all);
        std::mem::swap(&mut presses_before, &mut presses);
        any_struck = struck_now.into_inner();
        // Links come last, so contacts never leave a chain stretched. A
        // group is solved as if it were one body: its members' neighbours
        // were read before this pass, so nothing travels farther.
        for (i, pull) in links.pulls(bodies, after, link_work) {
            let state = &mut after[i as usize];
            let moved = PassState {
                shift: add(state.shift, pull.start),
                end: add(state.end, add(pull.start, pull.end)),
                off: add(state.off, pull.off),
                ..*state
            };
            *state = confine(&bodies[i as usize], moved, params, &model);
            any_struck |= state.struck;
        }
        std::mem::swap(&mut before, &mut after);
    }
    Solved { last: before, before_last: after }
}

/// Call `task` for every `TASK` bodies, with the first one's index, their
/// states and the entries of their relations (none if there are none at
/// all). `first` is the index of the first of `states`. One task stays on
/// this thread: waking others costs more than its pass.
fn each_task(first: usize, states: &mut [PassState], presses: &mut [Press], relations: &Relations, task: &(impl Fn(usize, &mut [PassState], &mut [Press]) + Sync)) {
    let tasks = states.len().div_ceil(TASK);
    if tasks <= 1 {
        task(first, states, presses);
        return;
    }
    let middle = tasks / 2 * TASK;
    let entries = if presses.is_empty() { 0 } else { relations.first(first + middle) - relations.first(first) };
    let (states, later_states) = states.split_at_mut(middle);
    let (presses, later_presses) = presses.split_at_mut(entries);
    rayon::join(
        || each_task(first, states, presses, relations, task),
        || each_task(first + middle, later_states, later_presses, relations, task),
    );
}

/// Where a body's relations want its start and its end; kept only to spare
/// the allocations.
#[derive(Default)]
pub(crate) struct Wishes {
    heavier: Vec<Heavier>,
    contacts: Contacts,
    starts: Vec<Wish>,
    ends: Vec<Wish>,
    /// For `together`.
    same_way: Vec<i64>,
}

impl Scratch for Wishes {
    fn match_room(&mut self, other: &Self) {
        match_room(&mut self.heavier, &other.heavier);
        self.contacts.match_room(&other.contacts);
        match_room(&mut self.starts, &other.starts);
        match_room(&mut self.ends, &other.ends);
        match_room(&mut self.same_way, &other.same_way);
    }
}

/// What the previous pass left behind.
#[derive(Clone, Copy)]
struct Before<'a> {
    states: &'a [PassState],
    presses: &'a [Press],
    /// What the visits to the pairs left of this pass.
    pairs: &'a PairTable,
    found: &'a Found,
    /// Some body is struck (see `PassContext`).
    any_struck: bool,
}

#[derive(Clone, Copy)]
struct Pass {
    first: bool,
    last: bool,
}

/// Body `i` after this pass: every push on it, as the visits to its pairs
/// left them, summed as integers, then kept near its path and in the walls.
/// `press`: what it leaves for its heavier neighbours.
fn relax(i: usize, scene: Scene, before: Before, model: &ContactModel, pass: Pass, press: &mut [Press], wishes: &mut Wishes) -> PassState {
    let Scene { bodies, relations, .. } = scene;
    let (body, me) = (&bodies[i], before.states[i]);
    let related = relations.of(i);
    press.fill(Press::default());
    if body.immovable || related.is_empty() {
        return me;
    }
    // A sleeper among sleepers, and nothing struck anywhere: none of its
    // relations takes part, so there is nothing to add up.
    if !before.any_struck && before.pairs.among_sleepers(i) {
        return me;
    }
    let entry = relations.first(i);
    let mut struck = me.struck;
    let mut until = 1.0_f32;
    let sleeps = body.asleep && !me.struck;
    let (mut end, mut off, mut pressed) = (me.end, sub(me.off, me.pressed), Fixed3::default());
    let (mut end_pushes, mut off_pushes, mut touched) = (0, 0, me.touched);
    let Wishes { starts, ends, heavier, .. } = &mut *wishes;
    starts.clear();
    ends.clear();
    heavier.clear();
    for (k, &j) in related.iter().enumerate() {
        if before.pairs.left_out(i, j as usize) {
            continue;
        }
        let share = before.pairs.share(entry + k, before.found);
        if !share.takes_part() {
            continue;
        }
        // Only a strike makes a relation act on a sleeper.
        struck |= sleeps;
        until = until.min(share.until());
        starts.extend(share.start());
        let place = share.end();
        ends.extend(place);
        if pass.last {
            end = add(end, share.rub());
        }
        end_pushes += u32::from(place.is_some());
        touched |= share.end_touches();
        if share.works_out() || share.takes_press() {
            // The lighter one works out the push, the heavier one takes it a
            // pass later. (One that sleeps works out nothing.)
            if share.works_out() {
                let (other, it) = (&bodies[j as usize], &before.states[j as usize]);
                heavier.push(Heavier { entry: k, off: it.off, pair: pair_state(body, &me, other, it, share.fixed(), pass) });
            } else {
                let theirs = before.presses[relations.mirror(entry + k)];
                pressed = add(pressed, theirs.push);
                off_pushes += u32::from(theirs.pushes());
                touched |= theirs.pushes();
            }
            // Friction, in the last pass.
            off = add(off, share.off());
            continue;
        }
        off = add(off, share.off());
        off_pushes += u32::from(share.off_pushes());
        touched |= share.off_touches();
    }
    if sleeps && !struck {
        return me;
    }
    finish_pass(body, me, Sums { end, off, pressed, end_pushes, off_pushes, touched, struck, until }, before, entry, scene, model, pass, press, wishes)
}

/// What a body's relations add up to in one pass.
struct Sums {
    end: Fixed3,
    off: Fixed3,
    pressed: Fixed3,
    end_pushes: u32,
    off_pushes: u32,
    touched: bool,
    struck: bool,
    until: f32,
}

/// The pass's state of a body from the sums over its relations.
#[allow(clippy::too_many_arguments)]
fn finish_pass(body: &Body, me: PassState, sums: Sums, before: Before, entry: usize, scene: Scene, model: &ContactModel, pass: Pass, press: &mut [Press], wishes: &mut Wishes) -> PassState {
    let Sums { mut end, off, mut pressed, end_pushes, mut off_pushes, touched, struck, until } = sums;
    let mut by_heavier = Fixed3::default();
    let Wishes { starts, ends, heavier, contacts, same_way } = wishes;
    if !heavier.is_empty() {
        let pressed_before = &before.presses[entry..entry + press.len()];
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
    if until < 1.0 {
        end = add(me.shift, to_fixed(vec3::scale(to_f32(sub(me.end, me.shift)), until)));
        ends.clear();
    }
    let by = together(starts, same_way);
    let moved = PassState {
        shift: add(me.shift, by),
        end: add(end, add(by, together(ends, same_way))),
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
    confine(body, moved, scene.params, model)
}

/// `relax` as it was before pairs were visited once: body `i` works out
/// every one of its relations from its own side. Kept to prove that one visit
/// per pair gives the same bits.
#[cfg(test)]
fn relax_from_one_side(i: usize, scene: Scene, before: Before, model: &ContactModel, pass: Pass, press: &mut [Press], wishes: &mut Wishes) -> PassState {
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
    let (mut end, mut off, mut pressed) = (me.end, sub(me.off, me.pressed), Fixed3::default());
    let (mut end_pushes, mut off_pushes, mut touched) = (0, 0, me.touched);
    let Wishes { starts, ends, heavier, .. } = &mut *wishes;
    starts.clear();
    ends.clear();
    heavier.clear();
    for (k, &j) in related.iter().enumerate() {
        let (other, it) = (&bodies[j as usize], &before.states[j as usize]);
        let other_sleeps = other.asleep && !it.struck;
        // Two bodies that stay asleep do nothing to each other. One that was
        // struck in this tick moves: the other must see its push, or the
        // struck one would give up momentum that nobody takes.
        if sleeps && (other_sleeps || (other.immovable && other.disp == [0; 3])) {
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
        let place = pair.places(model, pass.last);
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
                heavier.push(Heavier { entry: k, off: it.off, pair });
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
        let push = pair.momentum(model, pass.last);
        off = add(off, push.off);
        off_pushes += u32::from(push.pushes);
        touched |= push.touches;
    }
    if sleeps && !struck {
        return me;
    }
    finish_pass(body, me, Sums { end, off, pressed, end_pushes, off_pushes, touched, struck, until }, before, entry, scene, model, pass, press, wishes)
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

/// The relation of `body` with `other` as `light_body` wants it, seen from
/// `body`. `fixed`: whether the two can be pushed in this pass (`pair_pass`).
fn pair_state(body: &Body, me: &PassState, other: &Body, it: &PassState, fixed: [bool; 2], pass: Pass) -> PairState {
    PairState {
        me: Side { fixed: fixed[0], ..side(body, me, other, pass) },
        other: Side { fixed: fixed[1], ..side(other, it, body, pass) },
        reach: reach(body, other),
        start: to_f32(sub(add(start_offset(body, other), me.shift), it.shift)),
        end: to_f32(sub(sub(me.end, me.shift), sub(it.end, it.shift))),
        off: to_f32(sub(me.off, it.off)),
    }
}

/// What a relation needs to know of one of its bodies.
fn side(body: &Body, state: &PassState, other: &Body, pass: Pass) -> Side {
    let pushes = |counted: u32| if pass.first { first_pushes(body, other) } else { (counted as f32).max(1.0) };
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

pub(super) fn start_offset(a: &Body, b: &Body) -> Fixed3 {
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

impl Solved<'_> {
    /// Body `i` at the end of the tick. A dormant body woken here stays
    /// where it is until the next tick.
    pub fn finish(&self, i: usize, scene: Scene, woken: Wake) -> GrainMotion {
        let Scene { bodies, params, .. } = scene;
        let (body, state) = (&bodies[i], &self.last[i]);
        if body.asleep && !state.struck {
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
        let rest = if state.struck { 0 } else { next_rest(body.motion.rest, self.is_at_rest(i, moved, scene), &params.sleep) };
        // A linked group falls asleep as a whole (see `LinkGroups::build`).
        if params.sleep.ticks > 0 && rest >= params.sleep.ticks && !state.struck && !body.linked {
            return GrainMotion { pos, vel: [0; 3], rest, frac: [0; 3] };
        }
        let damping = if state.touched { params.linear_damping.to_f32() } else { 1.0 };
        // Only contacts lift a body out of something it stands on.
        let shift = if state.lifted { to_f32(state.shift) } else { [0.0; 3] };
        let carried = carried_velocity(shift, to_f32(state.off), params);
        // What the last tick could not store and what the impact estimate
        // set aside in this one are velocity like the rest: damped with it,
        // added before rounding, and the new left-over stored. Per body and
        // in whole 1/256 units, so no order or region split changes it.
        let left = [0, 1, 2].map(|a| remainder(body.motion.vel[a], body.motion.frac[a]) + state.kept[a]);
        let left = if damping == 1.0 { left } else { to_fixed(to_f32(left).map(|v| v * damping)) };
        let total = add(to_fixed(carried.map(|v| v * damping)), left);
        let stored = total.map(split);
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
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::for_diameter(2_000),
        };
        let body = |key, x| {
            let motion = GrainMotion { pos: [x, 0, 0], vel: [0; 3], rest: params.sleep.ticks - 1, frac: [0; 3] };
            Body::new(key, motion, SphereBody { diameter: 2_000, mass: 1 }, false, &params)
        };
        let bodies = [body(1, 0), body(2, 1_903)];
        let links = LinkGroups::default();
        let relations = Relations::of_bodies(&bodies, &links, 500);
        let scene = Scene { bodies: &bodies, links: &links, relations: &relations, params: &params };
        let mut last = [PassState::default(); 2];
        // Three units to spare. Both see a stationary neighbour in the
        // previous pass. Rounding 1.5 units inward twice costs four.
        for (step, sleeps) in [(1.5, false), (1.0, true)] {
            for (i, direction) in [1.0, -1.0].into_iter().enumerate() {
                last[i].end = to_fixed([direction * step, 0.0, 0.0]);
                let state = Solved { last: &last, before_last: &[PassState::default(); 2] };
                assert_eq!(state.finish(i, scene, Wake::None).rest == params.sleep.ticks, sleeps);
            }
        }
    }

    fn next(state: &mut u64, bound: usize) -> usize {
        *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((*state >> 33) % bound as u64) as usize
    }

    /// A pass that visits each pair once leaves every body, in every pass
    /// count, exactly what it got when each body worked out all its
    /// relations from its own side: piles that fall asleep and are struck
    /// awake, light bodies among heavy and immovable ones, spheres of
    /// several sizes that start inside each other or at the same point.
    #[test]
    fn one_visit_per_pair_gives_the_bits_of_two() {
        type Kind = (&'static str, [u32; 4], [i32; 4], [i16; 3], bool);
        let scenes: [Kind; 4] = [
            ("equal, sleeping", [1; 4], [2_000; 4], [0, -50, 0], true),
            ("mixed masses", [1, 1_000, 3, 40], [2_000, 3_000, 1_000, 2_000], [0, -50, 0], true),
            ("with immovable ones", [5, SphereBody::IMMOVABLE, 1, 20], [2_000, 2_500, 1_500, 2_000], [0, -50, 0], false),
            ("no gravity", [1, 7, 1, 2], [2_000; 4], [0; 3], false),
        ];
        let (mut slept, mut struck, mut pushed) = (0, 0, 0);
        for (name, masses, diameters, gravity, sleeping) in scenes {
            let params = SphereParams {
                diameter: 2_000,
                walls: BoxWalls { min: [0, 1_000, 0], max: [15_000, i32::MAX, 15_000] },
                gravity,
                contact_margin: 500,
                linear_damping: crate::Fraction::new(0.9),
                tangent_friction: crate::Fraction::new(0.2),
                sleep: if sleeping { SleepParams::for_diameter(2_000) } else { SleepParams::OFF },
            };
            let mut seed = 11;
            let mut grains: Vec<GrainMotion> = (0..384i32)
                .map(|i| {
                    let mut jitter = |span: usize| next(&mut seed, span) as i32 - span as i32 / 2;
                    // Every sixteenth begins where the one before it is.
                    let at = if i % 16 == 15 { i - 1 } else { i };
                    let pos = [at % 8 * 1_800 + 500, at / 64 * 2_000 + 2_000, at / 8 % 8 * 1_800 + 500];
                    let pos = if at == i { pos.map(|c| c + jitter(500)) } else { pos };
                    GrainMotion { pos, vel: [jitter(600) as i16, 0, jitter(600) as i16], rest: 0, frac: [0; 3] }
                })
                .collect();
            let links = LinkGroups::default();
            for tick in 0..240 {
                if tick % 60 == 59 {
                    // Throw a few at whatever has come to rest.
                    for grain in grains.iter_mut().step_by(37) {
                        *grain = GrainMotion { vel: [900, -1_500, -700], rest: 0, ..*grain };
                    }
                }
                let bodies: Vec<Body> = grains
                    .iter()
                    .enumerate()
                    .map(|(i, &m)| Body::new(i as u64 * 7 + 1, m, SphereBody { diameter: diameters[i % 4], mass: masses[i % 4] }, false, &params))
                    .collect();
                let relations = Relations::of_bodies(&bodies, &links, 500);
                let scene = Scene { bodies: &bodies, links: &links, relations: &relations, params: &params };
                let passes = [10, 10, 1, 2, 3][tick % 5];
                let reach = [16, 0][tick % 2];
                let (mut memory, mut memory_twice) = (SolveMemory::default(), SolveMemory::default());
                let once = solve_by(scene, passes, reach, Visits::Once, &mut memory);
                let twice = solve_by(scene, passes, reach, Visits::FromEachSide, &mut memory_twice);
                assert!(once.last == twice.last, "{name}, tick {tick}: the last pass differs");
                assert!(once.before_last == twice.before_last, "{name}, tick {tick}: the pass before the last differs");
                if tick % 3 == 0 {
                    // The same in memory that holds no tick's leftovers.
                    let (pairs, entries) = (relations.pair_count() as usize, relations.first(bodies.len()));
                    let mut garbage = SolveMemory { pass: PassMemory::garbage(pairs * (tick % 2), entries * (tick % 2)), ..SolveMemory::default() };
                    let dirty = solve(scene, passes, reach, &mut garbage);
                    assert!(dirty.last == once.last && dirty.before_last == once.before_last, "{name}, tick {tick}: garbage was read");
                }
                slept += bodies.iter().filter(|b| b.asleep).count();
                struck += once.last.iter().filter(|s| s.struck).count();
                pushed += once.last.iter().filter(|s| s.off_pushes > 0).count();
                grains = (0..bodies.len()).map(|i| once.finish(i, scene, Wake::None)).collect();
            }
        }
        assert!(slept > 1_000 && struck > 10 && pushed > 10_000, "{slept} asleep, {struck} struck, {pushed} pushed");
    }

    /// The memory of an earlier tick is only memory. Filled with what no
    /// tick could leave, and smaller or bigger than this tick needs, it
    /// gives the bits of fresh memory.
    #[test]
    fn what_an_earlier_tick_left_in_memory_is_never_read() {
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls { min: [0, 1_000, 0], max: [15_000, i32::MAX, 15_000] },
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::for_diameter(2_000),
        };
        let (masses, diameters) = ([1, 1_000, 3, 40], [2_000, 3_000, 1_000, 2_000]);
        let mut seed = 23;
        let mut grains: Vec<GrainMotion> = (0..384i32)
            .map(|i| {
                let mut jitter = |span: usize| next(&mut seed, span) as i32 - span as i32 / 2;
                let pos = [i % 8 * 1_800 + 500, i / 64 * 2_000 + 2_000, i / 8 % 8 * 1_800 + 500].map(|c| c + jitter(500));
                GrainMotion { pos, vel: [jitter(600) as i16, 0, jitter(600) as i16], rest: 0, frac: [0; 3] }
            })
            .collect();
        let links = LinkGroups::default();
        let mut acted = 0;
        for tick in 0..120 {
            if tick % 40 == 39 {
                for grain in grains.iter_mut().step_by(29) {
                    *grain = GrainMotion { vel: [900, -1_500, -700], rest: 0, ..*grain };
                }
            }
            let bodies: Vec<Body> = grains
                .iter()
                .enumerate()
                .map(|(i, &m)| Body::new(i as u64 + 1, m, SphereBody { diameter: diameters[i % 4], mass: masses[i % 4] }, false, &params))
                .collect();
            let relations = Relations::of_bodies(&bodies, &links, 500);
            let scene = Scene { bodies: &bodies, links: &links, relations: &relations, params: &params };
            let (passes, reach) = ([10, 1, 2][tick % 3], [16, 0][tick % 2]);
            let mut fresh_memory = SolveMemory::default();
            let fresh = solve(scene, passes, reach, &mut fresh_memory);
            let (pairs, entries) = (relations.pair_count() as usize, relations.first(bodies.len()));
            // Too small, just right, too big; then the same memory again.
            let mut memory = SolveMemory { pass: PassMemory::garbage(pairs * (tick % 3) / 2, entries * (tick % 3) / 2), ..SolveMemory::default() };
            for _ in 0..2 {
                let dirty = solve(scene, passes, reach, &mut memory);
                assert!(dirty.last == fresh.last && dirty.before_last == fresh.before_last, "tick {tick}");
            }
            acted += fresh.last.iter().filter(|s| s.off_pushes > 0).count();
            grains = (0..bodies.len()).map(|i| fresh.finish(i, scene, Wake::None)).collect();
        }
        assert!(acted > 5_000, "only {acted} bodies were pushed");
    }

    fn alone(motion: GrainMotion, params: &SphereParams, off: [f32; 3], kept: [f32; 3]) -> GrainMotion {
        let bodies = [Body::new(1, motion, SphereBody { diameter: 2_000, mass: 1 }, false, params)];
        let links = LinkGroups::default();
        let relations = Relations::of_bodies(&bodies, &links, 500);
        let scene = Scene { bodies: &bodies, links: &links, relations: &relations, params };
        let last = PassState { end: to_fixed(off), off: to_fixed(off), kept: to_fixed(kept), touched: true, ..PassState::default() };
        Solved { last: &[last], before_last: &[PassState::default()] }.finish(0, scene, Wake::None)
    }

    fn space(linear_damping: crate::Fraction, sleep: SleepParams) -> SphereParams {
        SphereParams { diameter: 2_000, walls: BoxWalls::OPEN, gravity: [0; 3], contact_margin: 500, linear_damping, tangent_friction: crate::Fraction::new(0.0), sleep }
    }

    #[test]
    fn gains_below_half_a_unit_add_up_over_ticks() {
        let params = space(crate::Fraction::new(1.0), SleepParams::OFF);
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
        let params = space(crate::Fraction::new(0.5), SleepParams::OFF);
        let motion = GrainMotion { vel: [1, 0, 0], frac: [64, 0, 0], ..GrainMotion::default() };
        // (1 + 1/4 + 1/4 set aside) halved.
        assert_eq!(alone(motion, &params, [1.0, 0.0, 0.0], [0.25, 0.0, 0.0]).exact_velocity(), [192, 0, 0]);
    }

    #[test]
    fn a_body_that_falls_asleep_or_sleeps_keeps_no_remainder() {
        let params = space(crate::Fraction::new(1.0), SleepParams::for_diameter(2_000));
        let dozing = GrainMotion { rest: params.sleep.ticks - 1, frac: [100, -128, 7], ..GrainMotion::default() };
        let slept = alone(dozing, &params, [0.0; 3], [0.25, 0.0, 0.0]);
        assert_eq!((slept.rest, slept.vel, slept.frac), (params.sleep.ticks, [0; 3], [0; 3]));
        let asleep = GrainMotion { frac: [100, -128, 7], ..slept };
        assert_eq!(alone(asleep, &params, [0.0; 3], [0.25, 0.0, 0.0]), slept);
    }
}
