//! The rest counter a grain carries between ticks.

use super::SleepParams;

/// Stored value of a grain woken by a contact last tick: it is awake and
/// seeds the wake-up of the grains resting on it.
pub const REST_WOKEN: u16 = u16::MAX;

/// Asleep: counted up to `sleep.ticks` (and not just woken).
#[inline]
pub(crate) fn is_asleep(rest: u16, sleep: &SleepParams) -> bool {
    sleep.ticks > 0 && rest >= sleep.ticks && rest != REST_WOKEN
}

/// Counter after an awake tick that ended `still` (moved and pushed little).
#[inline]
pub(crate) fn next_rest(rest: u16, still: bool, sleep: &SleepParams) -> u16 {
    if sleep.ticks == 0 || !still {
        return 0;
    }
    let counted = if rest == REST_WOKEN { 0 } else { rest };
    (counted + 1).min(sleep.ticks)
}
