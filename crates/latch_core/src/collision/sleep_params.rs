//! When grains fall asleep and wake up.

/// A grain whose end point moved at most `rest_speed` units per axis, and
/// whose contacts pushed it by at most `rest_overlap` units, for `ticks`
/// ticks in a row falls asleep: it is not moved, gets no gravity and is not
/// solved, but stays a solid, immovable obstacle. In the default solver it wakes when an awake
/// neighbour moves more than `wake_speed` units in a tick or approaches it
/// faster than that, when a wall it may rest on changes, or through
/// `RegionResolver::wake_box`; waking spreads upward (against gravity) to
/// every sleeping grain resting on a woken one, within the same tick.
///
/// The order-free solver wakes on a closing normal impact, excess
/// compression or loss of support. Explicit wakes travel up through
/// supports by at most the configured pass count per tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepParams {
    /// Ticks at rest before sleeping; 0 turns sleeping off.
    pub ticks: u16,
    pub rest_speed: i32,
    pub rest_overlap: i32,
    pub wake_speed: i32,
}

impl SleepParams {
    /// Never sleep.
    pub const OFF: Self = Self { ticks: 0, rest_speed: 0, rest_overlap: 0, wake_speed: 0 };

    /// Defaults for grains of `diameter`: 30 ticks at rest (0.48 s at the
    /// 16 ms tick), moving at most 1/50 of a diameter per tick and
    /// overlapping by at most 1/20; woken by a neighbour moving more than
    /// 1/25 of a diameter per tick.
    pub fn for_diameter(diameter: i32) -> Self {
        Self { ticks: 30, rest_speed: diameter / 50, rest_overlap: diameter / 20, wake_speed: diameter / 25 }
    }
}
