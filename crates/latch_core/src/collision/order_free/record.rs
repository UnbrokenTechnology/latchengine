//! What a body remembers of the push it is part of (issue #63).
//!
//! The impact estimate reaches `impact_reach` bodies from a strike and
//! starts anew every tick. A body at the edge of one estimate would meet
//! the next bodies of a long row as if it were alone, though a truck stands
//! behind it. So every body of an estimate keeps the mass behind it
//! (`ImpactRecord::behind`), and the next tick's estimate
//!
//! * counts a touching neighbour with a smaller value as one that pushes the
//!   body (`follows`), and takes it into the group while the reach lasts;
//! * counts the bodies ahead of its edge by the mass their records give
//!   (`ImpactRecord::ahead`): what its members give up for them is held in
//!   the record of the member at the edge (`ImpactRecord::held`);
//! * hands that on in the estimate that reaches those bodies.
//!
//! Held momentum is in no body's velocity. Nothing moves on the account of
//! bodies outside an estimate: an earlier account that let it (lending)
//! made momentum from nothing and was removed (`docs/order-free-solver.md`,
//! "What the record can and cannot make").
//!
//! Everything here is whole numbers read from the stored state of a body and
//! of its neighbours, so every server that holds them finds the same.

use super::body::Body;
use super::solver::Scene;
use crate::fixed::Fixed3;

/// A body's record while a tick is solved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark {
    /// `ImpactRecord::behind` as the tick will store it.
    pub behind: u32,
    /// Own mass plus that of all bodies that push this one (0: no record).
    pub load: u32,
    /// The estimate that solved this body in this tick, counted from 1.
    pub group: u32,
    /// `held` was written by that estimate: for the bodies outside it.
    pub fresh: bool,
    /// `ImpactRecord::ahead`, `held` and `budget` as the tick will store them.
    pub ahead: u32,
    pub held: Fixed3,
    pub budget: u64,
    /// The mass `held` is for: the bodies this one pushes and what they
    /// push; after an estimate, those of them outside it.
    pub front: u64,
    /// The speed of this body when what it holds was last written (1/256
    /// units, per axis, never negative): `seen` shows no more of it.
    pub pace: Fixed3,
    /// `ImpactRecord::waited` in this tick: ticks since the oldest part of
    /// `held` left the bodies. From `HELD_TICKS` on it is released.
    pub age: u32,
}

#[cfg(test)]
impl Mark {
    /// What a tick could never leave behind: read by mistake, it shows.
    pub const GARBAGE: Self = Self {
        behind: 77_777,
        load: 88_888,
        group: 1,
        fresh: true,
        ahead: 99_999,
        held: [55_555; 3],
        budget: 1 << 40,
        front: 3,
        pace: [44_444; 3],
        age: 5,
    };
}

/// The most ticks momentum may be held, out of every body's velocity. In
/// the tick in which a record's `Mark::age` reaches this, the estimate
/// hands what it holds to the bodies around (as far as the energy that
/// came with it pays) and drops the rest, and `finish` stores nothing held
/// for a body no estimate released. What an estimate holds anew takes the
/// greatest age of what was handed into it, so no part of it is younger
/// than it looks: momentum that left the bodies in tick `t` is back in
/// them, or gone, by tick `t + HELD_TICKS`.
pub(crate) const HELD_TICKS: u32 = 64;

/// `behind` is one of the bodies that push `ahead`, by their records: both
/// carry one, `behind`'s mass is the smaller, and they are within the
/// contact margin of each other. Sleeping bodies have no record.
#[inline]
pub(crate) fn follows(behind: &Body, ahead: &Body, margin: i32) -> bool {
    let (b, a) = (behind.motion.record.behind, ahead.motion.record.behind);
    b != 0 && b < a && !behind.asleep && !ahead.asleep && !behind.immovable && !ahead.immovable && within(behind, ahead, margin)
}

/// Surfaces within `margin`, in whole numbers.
fn within(a: &Body, b: &Body, margin: i32) -> bool {
    let apart: i128 = (0..3).map(|k| i128::from(i64::from(a.motion.pos[k]) - i64::from(b.motion.pos[k])).pow(2)).sum();
    let reach = i128::from(a.diameter) + i128::from(b.diameter) + 2 * i128::from(margin.max(0));
    4 * apart <= reach * reach
}

/// A body moves no faster than the contact margin in a tick. An estimate
/// holds its members back to half the margin in the tick of a hit, and the
/// bodies behind them, outside the estimate, can give way by as much. Faster
/// ones would run through the members, so above this speed nothing is
/// recorded, and nobody moves on the account of bodies outside the estimate.
#[inline]
pub(crate) fn is_calm(body: &Body, margin: i32) -> bool {
    let most = i128::from(i64::from(margin.max(0)) << 8).pow(2);
    body.off.iter().map(|c| i128::from(*c).pow(2)).sum::<i128>() <= most
}

/// A body's mass as a whole number (it is one: `SphereBody::mass`).
#[inline]
pub(crate) fn mass_of(body: &Body) -> u32 {
    body.mass as u32
}

/// The record body `i` starts the tick with: the stored one, cut down to
/// what still touches it.
///
/// * No record without a pusher or something pushed that still touches: a
///   body that left the row forgets it at once.
/// * The mass behind is at most the body's own plus that of its pushers as
///   they are now, so a row that broke forgets the far part one body a tick.
/// * The mass ahead is that of the bodies it pushes now with what they
///   push. What is held is for them; without any it is for the bodies
///   around (`Mark::front` is 0), and ends when its energy is used up.
/// * Asleep, immovable or faster than the margin in a tick (`is_calm`): none.
///   (`finish` stores none for a sleeper.)
pub(crate) fn carried(i: usize, scene: Scene) -> Mark {
    let Scene { bodies, relations, params, .. } = scene;
    let body = &bodies[i];
    let stored = body.motion.record;
    if stored.behind == 0 || body.asleep || body.immovable || !is_calm(body, params.contact_margin) {
        return Mark::default();
    }
    let (mut pushing, mut pushed, mut ahead) = (0u64, false, None::<u64>);
    for &j in relations.of(i) {
        let other = &bodies[j as usize];
        if follows(other, body, params.contact_margin) {
            pushing += u64::from(other.motion.record.behind);
            pushed = true;
        } else if follows(body, other, params.contact_margin) {
            ahead = Some(ahead.unwrap_or(0) + ahead_of(other));
        }
    }
    // What is held needs energy to give: without any it is dropped. That
    // momentum is lost; none is ever made. With nobody left to push (the
    // row broke, or a push from the other side turned it round) it is kept
    // for the bodies around, with half the energy each tick it waits.
    let budget = if ahead.is_some() { stored.energy() } else { stored.energy() / 2 };
    let held = if budget > 0 { stored.held.map(i64::from) } else { [0; 3] };
    if !pushed && ahead.is_none() && held == [0; 3] {
        return Mark::default();
    }
    let load = (u64::from(mass_of(body)) + pushing).min(u64::from(u32::MAX)) as u32;
    let budget = if held == [0; 3] { 0 } else { budget };
    Mark {
        behind: stored.behind.min(load),
        load,
        group: 0,
        fresh: false,
        ahead: ahead.unwrap_or(0).min(u64::from(u32::MAX)) as u32,
        front: ahead.unwrap_or(0),
        pace: body.off.map(i64::abs),
        age: if held == [0; 3] { 0 } else { stored.waited.saturating_add(1) },
        held,
        budget,
    }
}

/// A body's mass and that of the bodies it pushes, by its stored record.
#[inline]
pub(crate) fn ahead_of(body: &Body) -> u64 {
    u64::from(mass_of(body)) + u64::from(body.motion.record.ahead)
}

/// The same from the records of the bodies it pushes now, which is what
/// `carried` makes of its record in this tick. The body at the edge of the
/// last estimate stored what its neighbour knew a tick before; the
/// neighbour's own record is newer.
pub(crate) fn pushed_by(j: usize, scene: Scene) -> u64 {
    let Scene { bodies, relations, params, .. } = scene;
    let ahead = relations.of(j).iter().map(|&x| &bodies[x as usize]).filter(|x| follows(&bodies[j], x, params.contact_margin)).map(ahead_of);
    u64::from(mass_of(&bodies[j])) + ahead.sum::<u64>().min(u64::from(u32::MAX))
}

/// What to add to `other`'s momentum as body `me` sees it (and to `me`'s as
/// `other` sees it, with the opposite sign: both sides get the same
/// difference). A body that another holds a push for is seen as if it had
/// received its part: otherwise the passes would share out between the two
/// what the next estimate hands on anyway. What this tick's estimate wrote
/// is held for the bodies outside that estimate only.
#[inline]
pub(crate) fn seen(me: usize, other: usize, marks: &[Mark], bodies: &[Body], margin: i32) -> Fixed3 {
    let (mine, theirs) = (&marks[me], &marks[other]);
    let together = mine.group != 0 && mine.group == theirs.group;
    // An estimate has handed their part to the bodies it took in.
    // Never more than the speed of the body that holds (and 2.5 units, as
    // in the estimate): a push makes nothing faster than what pushes, and
    // the masses in the records can be wrong when pushes meet. Without
    // this bound two pushes meeting head-on made the passes throw a light
    // body off at 45 times the speed of the strikers.
    let part = |m: &Mark, _holder: &Body| {
        [0, 1, 2].map(|k| {
            let most = i128::from(m.pace[k]) + 640;
            if m.front == 0 { 0 } else { (i128::from(m.held[k]) / i128::from(m.front)).clamp(-most, most) as i64 }
        })
    };
    if mine.held != [0; 3] && !(mine.fresh && together) && follows(&bodies[me], &bodies[other], margin) {
        return part(mine, &bodies[me]);
    }
    if theirs.held != [0; 3] && !(theirs.fresh && together) && follows(&bodies[other], &bodies[me], margin) {
        return part(theirs, &bodies[other]).map(|v| -v);
    }
    [0; 3]
}

/// The mass a body is given when places are shared out with `other`: its own
/// and that of the bodies pushing it, `other` left out. The side with a row
/// behind it gives way less (still at most 2:1, see `pair_push`).
#[inline]
pub(crate) fn place_mass(body: &Body, other: &Body, margin: i32) -> i64 {
    let behind = body.motion.record.behind;
    if behind == 0 {
        return body.mass;
    }
    let rest = if follows(other, body, margin) { behind.saturating_sub(other.motion.record.behind) } else { behind };
    i64::from(rest).max(body.mass)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Fraction;
    use crate::collision::{BoxWalls, GrainMotion, ImpactRecord, SleepParams, SphereBody, SphereParams};

    fn params() -> SphereParams {
        SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0; 3],
            contact_margin: 500,
            linear_damping: Fraction::ALL,
            tangent_friction: Fraction::NONE,
            sleep: SleepParams::for_diameter(2_000),
        }
    }

    fn body(key: u64, x: i32, behind: u32, rest: u16) -> Body {
        let motion = GrainMotion { pos: [x, 0, 0], rest, record: ImpactRecord { behind, ..ImpactRecord::NONE }, ..GrainMotion::default() };
        Body::new(key, motion, SphereBody { diameter: 2_000, mass: 1 }, false, &params())
    }

    #[test]
    fn only_a_touching_body_with_a_smaller_record_pushes() {
        let p = params();
        let ahead = body(2, 2_000, 1_017, 0);
        assert!(follows(&body(1, 0, 1_016, 0), &ahead, 500));
        // Within the margin, and no farther.
        assert!(follows(&body(1, -500, 1_016, 0), &ahead, 500));
        assert!(!follows(&body(1, -501, 1_016, 0), &ahead, 500));
        // Not the other way round, not with the same mass behind, not without a record.
        assert!(!follows(&ahead, &body(1, 0, 1_016, 0), 500));
        assert!(!follows(&body(1, 0, 1_017, 0), &ahead, 500));
        assert!(!follows(&body(1, 0, 0, 0), &ahead, 500));
        // A sleeper pushes nothing and is not pushed.
        assert!(!follows(&body(1, 0, 1_016, p.sleep.ticks), &ahead, 500));
        assert!(!follows(&body(1, 0, 1_016, 0), &body(2, 2_000, 1_017, p.sleep.ticks), 500));
    }

    #[test]
    fn places_are_shared_by_the_mass_behind_without_the_other_body() {
        let (rear, front, none) = (body(1, 0, 1_016, 0), body(2, 2_000, 1_017, 0), body(3, 4_000, 0, 0));
        assert_eq!(place_mass(&rear, &front, 500), 1_016);
        assert_eq!(place_mass(&front, &rear, 500), 1);
        assert_eq!(place_mass(&front, &none, 500), 1_017);
        assert_eq!(place_mass(&none, &front, 500), 1);
    }
}
