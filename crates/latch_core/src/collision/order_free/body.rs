//! One sphere as the order-free solver sees it.

use crate::fixed::{from_units, remainder, Fixed3};
use crate::collision::rest_state::{is_asleep, REST_WOKEN};
use crate::collision::{BoxWalls, GrainMotion, SphereBody, SphereParams};

/// A sphere at the start of the tick. Built from its own stored state (and,
/// if it is linked, from that of the spheres it is linked with), so every
/// server that holds those builds the same body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    /// Stable identity; the only thing ties are broken by.
    pub key: u64,
    pub motion: GrainMotion,
    pub diameter: i32,
    pub mass: i64,
    /// Infinite mass: moves by its velocity, whatever it meets.
    pub immovable: bool,
    /// Limits on this sphere's centre.
    pub walls: BoxWalls,
    /// Displacement over the tick if nothing but the walls and the body's
    /// links is in the way.
    pub disp: [i32; 3],
    /// Velocity at the end of the tick if nothing else is in the way, with
    /// the part below one unit that is stored (`GrainMotion::frac`): the
    /// whole solver works with the exact velocity, so no part of a body's
    /// momentum or energy is outside what it accounts for.
    pub off: Fixed3,
    /// Stored velocity below one unit that `off` does not hold (a linked
    /// body, whose `off` comes from its group's free motion). `finish` adds
    /// it to what is stored.
    pub left: Fixed3,
    /// Sleeping: does not move this tick unless something strikes it.
    pub asleep: bool,
    /// Woken through its support last tick or by a box this tick.
    /// A direct strike alone does not start a support wave.
    pub wakes_above: bool,
    /// Begins the tick not falling, though there is gravity: something held
    /// it up in the last tick.
    pub supported: bool,
    /// Held by a link to another body.
    pub linked: bool,
}

impl Body {
    /// `boxed`: a wake box holds the sphere this tick.
    pub fn new(key: u64, motion: GrainMotion, shape: SphereBody, boxed: bool, params: &SphereParams) -> Self {
        let immovable = shape.mass == SphereBody::IMMOVABLE;
        let sleeping = !immovable && is_asleep(motion.rest, &params.sleep);
        let woken = !immovable && motion.rest == REST_WOKEN && params.sleep.ticks > 0;
        let mut body = Self {
            key,
            motion,
            diameter: shape.diameter,
            mass: i64::from(shape.mass),
            immovable,
            walls: if immovable { BoxWalls::OPEN } else { walls_for(shape.diameter, params) },
            disp: [0; 3],
            off: [0; 3],
            left: [0; 3],
            asleep: sleeping && !boxed,
            wakes_above: woken || (sleeping && boxed),
            supported: is_supported(&motion, params),
            linked: false,
        };
        if !body.asleep {
            body.set_free_path(params);
        }
        body
    }

    /// Move by velocity plus gravity, kept inside the walls.
    pub fn set_free_path(&mut self, params: &SphereParams) {
        let gravity = if self.immovable { [0; 3] } else { params.gravity };
        let free = [0, 1, 2].map(|a| {
            (i32::from(self.motion.vel[a]) + i32::from(gravity[a])).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
        });
        self.disp = self.inside_walls(free);
        // The part below one unit goes with the velocity, except along an
        // axis on which a wall cuts the path: the wall takes that too.
        let whole = from_units(self.disp);
        let below = self.stored_below_one();
        self.off = [0, 1, 2].map(|a| whole[a] + if self.disp[a] == free[a] { below[a] } else { 0 });
        self.left = [0; 3];
    }

    /// The stored velocity below one unit, in 1/256 units.
    pub fn stored_below_one(&self) -> Fixed3 {
        [0, 1, 2].map(|a| remainder(self.motion.vel[a], self.motion.frac[a]))
    }

    /// `disp`, cut where it would leave the walls.
    pub fn inside_walls(&self, disp: [i32; 3]) -> [i32; 3] {
        [0, 1, 2].map(|a| {
            let start = i64::from(self.motion.pos[a]);
            let (lo, hi) = (i64::from(self.walls.min[a]), i64::from(self.walls.max[a]));
            let end = (start + i64::from(disp[a])).max(lo).min(hi);
            (end - start).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        })
    }

    /// Stays where it is whatever happens around it, unless struck.
    pub fn is_still(&self) -> bool {
        self.asleep || (self.immovable && self.disp == [0; 3])
    }
}

/// A body falling freely gains a tick of gravity per tick; one slower than
/// half of that is not falling.
fn is_supported(motion: &GrainMotion, params: &SphereParams) -> bool {
    let dot = |v: [i16; 3]| -> i64 { (0..3).map(|a| i64::from(v[a]) * i64::from(params.gravity[a])).sum() };
    let gravity_sq = dot(params.gravity);
    gravity_sq > 0 && 2 * dot(motion.vel) < gravity_sq
}

/// `params.walls` holds limits for the centre of a sphere of
/// `params.diameter`; a bigger sphere stops farther from the wall by the
/// difference of the radii. A side without a wall stays without one.
fn walls_for(diameter: i32, params: &SphereParams) -> BoxWalls {
    let inset = (i64::from(diameter) - i64::from(params.diameter)).div_euclid(2);
    let shift = |limit: i32, by: i64| match limit {
        i32::MIN | i32::MAX => limit,
        _ => (i64::from(limit) + by).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
    };
    BoxWalls { min: params.walls.min.map(|l| shift(l, inset)), max: params.walls.max.map(|l| shift(l, -inset)) }
}
