//! One grain as the partition sorts it.

use super::GrainMotion;

/// A grain's snapshot state, this tick's predicted displacement, grid cell
/// and solver row.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GrainRecord {
    pub motion: GrainMotion,
    /// Displacement over this tick if nothing is hit: velocity plus gravity
    /// (zero for a sleeping grain), in units.
    pub disp: [i32; 3],
    /// Largest `|disp|` over the axes.
    pub speed: u32,
    /// Absolute grid cell of the start position (`floor(pos / cell_size)`).
    pub cell: [i32; 3],
    /// Rank by key, falling back to entity id for unkeyed grains.
    pub row: u32,
    /// `ASLEEP`, `WAKE_SEED`, `FALLING`, `LANDING` and `AIRBORNE` bits.
    pub flags: u8,
}

/// The grain sleeps this tick: no motion, a fixed obstacle.
pub(crate) const ASLEEP: u8 = 1;
/// The grain was woken for this tick; grains resting on it wake too.
pub(crate) const WAKE_SEED: u8 = 2;
/// The grain sleeps in a locked cluster that moves this tick: it moves by
/// exactly `disp`, like every grain of its cluster, and is not solved.
pub(crate) const FALLING: u8 = 4;
/// Its cluster meets something solid this tick: it moves by `disp` (the way
/// left) and ends the tick awake, with no velocity.
pub(crate) const LANDING: u8 = 8;
/// No chain of touching grains leads from it to a wall that carries weight.
/// Only set with locked sleeping on.
pub(crate) const AIRBORNE: u8 = 16;
