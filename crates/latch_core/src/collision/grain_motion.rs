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
/// gets the old behaviour: each tick's remainder is forgotten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GrainMotion {
    pub pos: [i32; 3],
    pub vel: [i16; 3],
    pub rest: u16,
    /// Encoded by the solver (see `order_free::fixed::split`): keep or zero it, nothing else.
    pub frac: [i8; 3],
}
