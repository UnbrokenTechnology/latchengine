//! Position and velocity of one grain, in engine units.

/// Position (10 µm units), velocity (units per tick) and rest counter of
/// one grain. `rest` counts ticks at rest; at `SleepParams::ticks` the grain
/// is asleep. It is motion state like velocity (store it with the velocity
/// component, so it rolls back with it); games only need to keep it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GrainMotion {
    pub pos: [i32; 3],
    pub vel: [i16; 3],
    pub rest: u16,
}
