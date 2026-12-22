//! Position and velocity of one grain, in engine units.

/// Position (10 µm units), velocity (units per tick) and rest counter of
/// one grain. `rest` counts ticks at rest; at `SleepParams::ticks` the grain
/// is asleep. It is motion state like velocity (store it with the velocity
/// component, so it rolls back with it); games only need to keep it.
///
/// `frac` is the part of the velocity below one unit that `vel` cannot hold,
/// in 1/256 units, so that a gain smaller than half a unit per tick adds up
/// over ticks and is not rounded away each time. Only the order-free solver
/// writes it; it is zero for a sleeping grain. It is motion state too: store
/// it next to `vel`, copy it wherever `vel` goes, and set it to zero when the
/// game sets a velocity itself. A game that does not store it (loads zero)
/// forgets each tick's remainder, as before. A velocity component of three
/// `i16`, the `u16` rest counter and these three bytes needs a fourth named
/// byte: components are hashed and copied as bytes, so none may be padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GrainMotion {
    pub pos: [i32; 3],
    pub vel: [i16; 3],
    pub rest: u16,
    /// Encoded by the solver (see `order_free::fixed::split`): keep or zero it, nothing else.
    pub frac: [i8; 3],
    /// What the last impact left behind (order-free solver only). Motion
    /// state like `frac`: store it, copy it wherever `vel` goes, and zero it
    /// when the game sets a velocity itself. A game that does not store it
    /// (loads zero) gets the solver without it.
    pub record: ImpactRecord,
}

/// What a body remembers of the push it is part of, from one tick to the
/// next (issue #63, see `docs/order-free-solver.md`). All zero: no record.
/// Written by the order-free solver only; a game keeps or zeroes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct ImpactRecord {
    /// Mass of the bodies that push this one, itself included: the bodies
    /// behind it in the last impact estimate it was part of. A touching
    /// neighbour with a smaller value is one of those that push it.
    pub behind: u32,
    /// Mass of the bodies this one pushes, itself left out: those ahead of
    /// it in the last impact estimate, and what they push in turn.
    pub ahead: u32,
    /// Momentum (mass times 1/256 units
    /// per tick) that the bodies behind have given up already and the bodies
    /// ahead have not received yet. It is in no body's velocity while it is
    /// here.
    pub held: [i32; 3],
    /// The kinetic energy (mass times squared velocity in 1/256 units, low
    /// and high half of a `u64`) that `held` may give to the bodies ahead:
    /// what the bodies behind lost when they gave it up.
    pub budget: [u32; 2],
    /// Ticks since the oldest part of `held` left the bodies' velocities.
    /// At 64 (`HELD_TICKS`) the push is released: handed to the bodies
    /// around as far as `budget` pays for, and the rest dropped. So no
    /// momentum is out of the bodies for longer than that.
    pub waited: u32,
}

impl ImpactRecord {
    /// No record.
    pub const NONE: Self = Self { behind: 0, ahead: 0, held: [0; 3], budget: [0; 2], waited: 0 };

    /// `budget` as one number.
    pub fn energy(&self) -> u64 {
        u64::from(self.budget[0]) | u64::from(self.budget[1]) << 32
    }
}

impl GrainMotion {
    /// The velocity with its remainder, in 1/256 units per tick.
    pub fn exact_velocity(&self) -> [i32; 3] {
        [0, 1, 2].map(|a| {
            // `+128` is stored as `-128` below a negative whole.
            let left = if self.frac[a] == -128 && self.vel[a] < 0 { 128 } else { i32::from(self.frac[a]) };
            i32::from(self.vel[a]) * 256 + left
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Components are hashed and copied as bytes: the size is part of what
    // servers exchange, and a record of 32 bytes has no padding.
    #[test]
    fn a_grain_is_fifty_six_bytes() {
        assert_eq!(std::mem::size_of::<ImpactRecord>(), 32);
        assert_eq!(std::mem::size_of::<GrainMotion>(), 56);
    }
}
