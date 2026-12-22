//! Where between two ticks the display is, seen from the client.

use latch_core::time::{TICK_DURATION, TICK_NANOS};
use std::time::Instant;

/// Further off than this the server's clock moved (it let time go, or
/// frames were lost): follow it at once.
const SNAP_NANOS: i128 = 4 * TICK_NANOS as i128;

/// Guesses the server's tick clock from the times its states arrive.
///
/// A state can come late but never early, so the earliest arrival is the
/// best guess; it gives way slowly, so that one early state is not kept for
/// ever. For showing only: no game state depends on it.
#[derive(Default)]
pub(crate) struct PlayoutClock {
    /// When the clock began, and when tick 0 would have arrived after that.
    zero: Option<(Instant, i128)>,
    shown: u64,
}

impl PlayoutClock {
    pub fn arrived(&mut self, tick: u64, now: Instant) {
        let start = self.zero.map_or(now, |(start, _)| start);
        let at = now.duration_since(start).as_nanos() as i128;
        let offset = at - i128::from(tick) * i128::from(TICK_NANOS);
        let offset = match self.zero {
            Some((_, old)) if offset > old && offset - old <= SNAP_NANOS => {
                old + (offset - old) / 64
            }
            _ => offset,
        };
        self.zero = Some((start, offset));
    }

    pub fn show(&mut self, tick: u64) {
        self.shown = tick;
    }

    /// 0 when the state shown has just come, 1 when the next one is due.
    pub fn alpha(&self, now: Instant) -> f32 {
        let Some((start, offset)) = self.zero else {
            return 0.;
        };
        let at = now.duration_since(start).as_nanos() as i128;
        let since = at - offset - i128::from(self.shown) * i128::from(TICK_NANOS);
        (since as f64 / TICK_DURATION.as_nanos() as f64).clamp(0., 1.) as f32
    }
}

#[test]
fn alpha_follows_the_earliest_arrivals_and_a_moved_clock() {
    let start = Instant::now();
    let ms = |ms: u64| start + std::time::Duration::from_millis(ms);
    let mut clock = PlayoutClock::default();
    assert_eq!(clock.alpha(start), 0.);
    clock.arrived(10, ms(0));
    clock.show(10);
    assert_eq!(clock.alpha(ms(4)), 0.25);
    assert_eq!(clock.alpha(ms(99)), 1.);
    // Four ms late: the clock hardly moves.
    clock.arrived(11, ms(20));
    clock.show(11);
    assert!((clock.alpha(ms(24)) - 0.5).abs() < 0.01);
    // A second late: the server let time go, so start again from here.
    clock.arrived(12, ms(1032));
    clock.show(12);
    assert_eq!(clock.alpha(ms(1032)), 0.);
    assert_eq!(clock.alpha(ms(1040)), 0.5);
}
