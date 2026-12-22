//! Response of one grain to one contact: start overlap and swept impact.

use super::fallback_normal::fallback_normal;
use super::sweep_toi::first_touch;
use crate::fixed::{add, along, dot, length_and_unit, part, ratio, scale, sub, unit, Fixed3, UNIT};

/// The grain being solved, as offsets from its stored start position:
/// `shift` moves its start out of overlaps it began the tick with (this
/// adds no velocity), `off` is its displacement over the tick from the
/// shifted start (this becomes its velocity).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mover {
    pub shift: Fixed3,
    pub off: Fixed3,
    /// Some swept contact was active.
    pub touched: bool,
    /// Largest correction a contact applied this sweep.
    pub worst_push: i64,
}

/// A neighbour as the mover sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Neighbour {
    /// Mover's stored start minus the neighbour's stored start.
    pub rel_start: Fixed3,
    /// Neighbour's start shift and displacement.
    pub shift: Fixed3,
    pub off: Fixed3,
    /// The neighbour's motion this tick is settled (asleep: it stays, or
    /// moves with its locked cluster): the mover takes the whole correction
    /// instead of half.
    pub fixed: bool,
    /// The neighbour belongs to another region (its path here is a guess).
    pub halo: bool,
    /// Mover and neighbour are both in flight: nothing holds either of them.
    pub airborne: bool,
    /// The neighbour moves faster than the mover this tick (ties broken by row).
    pub faster: bool,
    /// Storage rows of the mover and the neighbour, which pick the normal
    /// if the two centres coincide.
    pub rows: (u32, u32),
}

/// Contact constants: lengths in 1/256 of a unit, shares and `up` in 2^30ths.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ContactModel {
    /// Centre distance at touch (sum of radii).
    pub reach: i64,
    /// Share of the tangential relative displacement removed per contact and tick.
    pub friction: i64,
    /// Unit vector against gravity (zero without gravity).
    pub up: Fixed3,
    /// Squared relative displacement below which a contact counts as
    /// resting, so shock propagation applies.
    pub resting_sq: i64,
}

impl ContactModel {
    /// The mover's share of a correction along `n` (from the neighbour to
    /// the mover); the neighbour's own share is one minus it. A fixed
    /// neighbour leaves all of it to the mover. In a resting contact the
    /// upper grain takes more, all of it once the normal is within 60° of
    /// vertical (shock propagation, Guendelman et al. 2003): a stack swept
    /// bottom-up then settles in one sweep instead of needing many. Two
    /// grains meeting faster split it (momentum is shared), except across a
    /// region seam: there each side only guesses the other's path and would
    /// take its full share against that guess, so only the faster grain
    /// responds. In the final sweep (`shock`) every contact uses the
    /// height rule, so each grain ends on the final position of what it
    /// rests on.
    #[inline]
    fn share(&self, nb: &Neighbour, n: Fixed3, q: Fixed3, shock: bool) -> i64 {
        if nb.fixed {
            return UNIT;
        }
        if !shock && dot(q, q) > self.resting_sq {
            return match (nb.halo, nb.faster) {
                (false, _) => UNIT / 2,
                (true, true) => 0,
                (true, false) => UNIT,
            };
        }
        UNIT / 2 + along(n, self.up).clamp(-UNIT / 2, UNIT / 2)
    }
}

impl Neighbour {
    #[inline]
    fn unit(&self, v: Fixed3) -> Fixed3 {
        unit(v).unwrap_or_else(|| self.fallback())
    }

    /// Length and unit vector of `v`.
    #[inline]
    fn length_and_unit(&self, v: Fixed3) -> (i64, Fixed3) {
        length_and_unit(v).unwrap_or_else(|| (0, self.fallback()))
    }

    fn fallback(&self) -> Fixed3 {
        fallback_normal(u64::from(self.rows.0), u64::from(self.rows.1))
    }
}

/// Move the mover's start out of an overlap with the neighbour's start
/// (its share of it). Returns the overlap seen.
#[inline]
pub(crate) fn separate_starts(mover: &mut Mover, nb: &Neighbour, model: &ContactModel) -> i64 {
    let s = add(nb.rel_start, sub(mover.shift, nb.shift));
    if dot(s, s) >= model.reach * model.reach {
        return 0;
    }
    let (apart, n) = nb.length_and_unit(s);
    let overlap = model.reach - apart;
    let q = sub(mover.off, nb.off);
    mover.shift = add(mover.shift, scale(n, part(overlap, model.share(nb, n, q, true))));
    overlap
}

/// Where to take the neighbour's end point. A halo grain moving faster
/// than resting may be stopped anywhere along its predicted path by grains
/// this region does not see, so against it the mover keeps clear of the
/// nearest point of that whole path (its capsule), not of its predicted end.
/// A sleeping neighbour's path is known, not guessed. Two grains in flight
/// that move nearly alike keep doing so: the mover may follow the neighbour.
#[inline]
fn guessed_end(nb: &Neighbour, s: Fixed3, mover_off: Fixed3, model: &ContactModel) -> Fixed3 {
    if !nb.halo || nb.fixed || dot(nb.off, nb.off) <= model.resting_sq {
        return nb.off;
    }
    if nb.airborne {
        let apart = sub(mover_off, nb.off);
        if dot(apart, apart) <= model.resting_sq {
            return nb.off;
        }
    }
    // Mover's end relative to the neighbour's start, projected on its path.
    let end = add(s, mover_off);
    let len_sq = dot(nb.off, nb.off);
    scale(nb.off, ratio(dot(end, nb.off), len_sq))
}

/// Find when the two paths (from the shifted starts) first touch this tick;
/// if they do, take the contact normal at that moment and push the mover's
/// end point out to the plane one `reach` (or the start distance, if they
/// still overlap at the start) from the neighbour's end along it
/// (so the mover stops where it was at impact, keeping any sliding along the
/// plane); in the final sweep (`last`) shares follow the shock rule and
/// friction damps the tangential relative displacement. Returns the
/// correction applied (0 if none).
#[inline]
pub(crate) fn respond(mover: &mut Mover, nb: &Neighbour, model: &ContactModel, last: bool) -> i64 {
    let s = add(nb.rel_start, sub(mover.shift, nb.shift));
    let nb_off = guessed_end(nb, s, mover.off, model);
    let q = sub(mover.off, nb_off);
    let Some((t, at)) = first_touch(s, q, model.reach) else {
        return 0;
    };
    mover.touched = true;
    // Pairs still overlapping at the (shifted) start may not get closer;
    // removing that overlap is the start shift's job, so it adds no velocity.
    let (target, n) = if t == 0 {
        let (apart, n) = nb.length_and_unit(s);
        (model.reach.min(apart), n)
    } else {
        (model.reach, nb.unit(at))
    };
    let share = model.share(nb, n, q, last);
    if share == 0 {
        return 0;
    }
    let push = part((target - along(add(s, q), n)).max(0), share);
    mover.off = add(mover.off, scale(n, push));
    if last {
        let rel = sub(mover.off, nb_off);
        let tangent = sub(rel, scale(n, along(rel, n)));
        mover.off = sub(mover.off, scale(tangent, part(model.friction, share)));
    }
    mover.worst_push = mover.worst_push.max(push);
    push
}
