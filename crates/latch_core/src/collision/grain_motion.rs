//! Position and velocity of one grain, in engine units.

/// Position (10 µm units) and velocity (units per tick) of one grain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GrainMotion {
    pub pos: [i32; 2],
    pub vel: [i16; 2],
}
