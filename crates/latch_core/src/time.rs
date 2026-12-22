//! Fixed-step simulation time and presentation interpolation.

use std::time::{Duration, Instant};

/// Power of two behind the tick length: a tick number is whole milliseconds
/// since the simulation started shifted right by this (`ms >> TICK_SHIFT`).
pub const TICK_SHIFT: u32 = 4;
/// Length of one simulation tick in whole milliseconds: exactly 16 ms (62.5 Hz).
/// This is the one source of the tick length; everything else derives from it.
pub const TICK_MS: u64 = 1 << TICK_SHIFT;
/// Length of one tick in nanoseconds, exact.
pub const TICK_NANOS: u64 = TICK_MS * 1_000_000;
pub const TICK_DURATION: Duration = Duration::from_millis(TICK_MS);
/// Exactly 62.5. For reporting and presentation only.
pub const TICK_RATE_HZ: f64 = 1_000.0 / TICK_MS as f64;
/// Nearest f32 to 0.016 s, so not exact. Only for f32 code outside the
/// simulation clock (shaders and the older examples). The clock itself counts
/// integer nanoseconds.
pub const TICK_DURATION_SECS: f32 = TICK_DURATION.as_secs_f32();
pub const MAX_TICKS_PER_FRAME: u32 = 4;

/// The tick that is running `ms` whole milliseconds after the simulation started.
pub const fn tick_at(ms: u64) -> u64 {
    ms >> TICK_SHIFT
}

/// Milliseconds from the simulation start to the start of `tick`.
pub const fn tick_start_ms(tick: u64) -> u64 {
    tick * TICK_MS
}

/// Local play can recover a short hitch in at most three full batches.
/// Longer gaps pause the local clock. A network client must instead resync
/// to the authority before predicting again.
const MAX_LOCAL_LAG: Duration = TICK_DURATION.saturating_mul(3 * MAX_TICKS_PER_FRAME);

pub(crate) fn elapsed_ticks(ticks: u64) -> Duration {
    let nanos = u128::from(ticks) * u128::from(TICK_NANOS);
    Duration::new(
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

/// Only the unspent wall time lives here. The simulation owns its tick ID.
#[derive(Default)]
pub(crate) struct FrameClock {
    lag: Duration,
    pub paused: Duration,
}

impl FrameClock {
    pub fn add(&mut self, elapsed: Duration) -> u32 {
        let accepted = elapsed.min(MAX_LOCAL_LAG - self.lag);
        self.lag += accepted;
        self.paused = self.paused.saturating_add(elapsed - accepted);
        self.debt().min(u64::from(MAX_TICKS_PER_FRAME)) as u32
    }

    pub fn consume(&mut self) {
        self.lag -= TICK_DURATION;
    }

    pub fn debt(&self) -> u64 {
        (self.lag.as_nanos() / u128::from(TICK_NANOS)).min(u128::from(u64::MAX)) as u64
    }

    pub fn until_tick(&self) -> Duration {
        TICK_DURATION.saturating_sub(self.lag)
    }

    pub fn alpha(&self) -> f32 {
        // Integer nanoseconds, both exact in f64; only the ratio is rounded.
        (self.lag.min(TICK_DURATION).as_nanos() as f64 / TICK_NANOS as f64) as f32
    }
}

/// Standalone clock for examples that drive a World directly.
pub struct SimulationTime {
    tick_count: u64,
    last_update: Instant,
    clock: FrameClock,
}

impl SimulationTime {
    pub fn new() -> Self {
        Self {
            tick_count: 0,
            last_update: Instant::now(),
            clock: FrameClock::default(),
        }
    }

    pub fn tick_count(&self) -> u64 {
        self.tick_count
    }

    pub fn total_time(&self) -> Duration {
        elapsed_ticks(self.tick_count)
    }

    pub fn paused_time(&self) -> Duration {
        self.clock.paused
    }

    pub fn delta_time(&self) -> Duration {
        TICK_DURATION
    }

    pub fn update(&mut self) -> u32 {
        let now = Instant::now();
        let ticks = self.clock.add(now.duration_since(self.last_update));
        self.last_update = now;
        for _ in 0..ticks {
            self.clock.consume();
            self.tick_count += 1;
        }
        ticks
    }

    pub fn interpolation_alpha(&self) -> f32 {
        self.clock.alpha()
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

impl Default for SimulationTime {
    fn default() -> Self {
        Self::new()
    }
}

/// [`TickInput::mouse_x`] and `mouse_y` at the edge of the window.
pub const MOUSE_EDGE: i32 = 1 << 16;

/// Input event for a single tick. The mouse is measured from the middle of
/// the window, in whole steps of 1 / [`MOUSE_EDGE`] of the way to its edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickInput {
    pub tick: u64,
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub mouse_pressed: bool,
}

/// Input recorder for replay validation
pub struct InputRecorder {
    inputs: Vec<TickInput>,
    recording: bool,
    playback_index: usize,
}

impl InputRecorder {
    pub fn new() -> Self {
        Self {
            inputs: Vec::new(),
            recording: false,
            playback_index: 0,
        }
    }

    /// Start recording inputs
    pub fn start_recording(&mut self) {
        self.inputs.clear();
        self.recording = true;
        self.playback_index = 0;
    }

    /// Stop recording
    pub fn stop_recording(&mut self) {
        self.recording = false;
    }

    /// Record input for this tick
    pub fn record(&mut self, input: TickInput) {
        if self.recording {
            self.inputs.push(input);
        }
    }

    /// Get recorded input for playback (returns None if replay finished)
    pub fn playback(&mut self, tick: u64) -> Option<TickInput> {
        if self.playback_index < self.inputs.len() {
            let input = self.inputs[self.playback_index];
            if input.tick == tick {
                self.playback_index += 1;
                return Some(input);
            }
        }
        None
    }

    /// Start replay from beginning
    pub fn start_playback(&mut self) {
        self.playback_index = 0;
    }

    /// Check if currently recording
    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Get number of recorded inputs
    pub fn input_count(&self) -> usize {
        self.inputs.len()
    }

    /// Export recorded inputs (for saving to file)
    pub fn export(&self) -> &[TickInput] {
        &self.inputs
    }

    /// Import recorded inputs (from file)
    pub fn import(&mut self, inputs: Vec<TickInput>) {
        self.inputs = inputs;
        self.playback_index = 0;
    }
}

impl Default for InputRecorder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frame lengths of a display at `hz`, in whole nanoseconds, that add up
    /// to exactly one second every `hz` frames.
    fn frames(hz: u64) -> impl Iterator<Item = Duration> {
        (0u64..).map(move |i| {
            let at = |n: u64| (n % hz) * 1_000_000_000 / hz + n / hz * 1_000_000_000;
            Duration::from_nanos(at(i + 1) - at(i))
        })
    }

    /// Feed one frame and run every tick it allows, as `Game::advance` does.
    fn run(clock: &mut FrameClock, elapsed: Duration) -> u64 {
        let ticks = clock.add(elapsed);
        for _ in 0..ticks {
            clock.consume();
        }
        u64::from(ticks)
    }

    #[test]
    fn tick_is_exactly_16_ms() {
        assert_eq!(TICK_MS, 16);
        assert_eq!(TICK_NANOS, 16_000_000);
        assert_eq!(TICK_DURATION.as_nanos(), 16_000_000);
        assert_eq!(TICK_DURATION, Duration::from_millis(16));
        assert_eq!(TICK_RATE_HZ, 62.5);
        assert_eq!(elapsed_ticks(1), TICK_DURATION);
        assert_eq!(elapsed_ticks(125), Duration::from_secs(2));
        assert_eq!(SimulationTime::new().delta_time(), TICK_DURATION);
    }

    #[test]
    fn tick_number_is_milliseconds_shifted_right_by_four() {
        for ms in 0..200_000u64 {
            assert_eq!(tick_at(ms), ms / 16);
            assert_eq!(tick_at(ms), ms >> 4);
            let tick = tick_at(ms);
            assert!(tick_start_ms(tick) <= ms && ms < tick_start_ms(tick + 1));
        }
        assert_eq!(tick_at(1_000), 62);
        assert_eq!(tick_at(3_000), 187);
        assert_eq!(tick_at(u64::MAX), u64::MAX >> 4);
        assert_eq!(tick_start_ms(62_500), 1_000_000);
        // A day of ticks lands on whole milliseconds and back on the same tick.
        let day = 24 * 60 * 60 * 1_000;
        assert_eq!(tick_at(day), 5_400_000);
        assert_eq!(elapsed_ticks(tick_at(day)), Duration::from_millis(day));
    }

    #[test]
    fn long_runs_do_not_drift_at_any_display_rate() {
        for hz in [30, 60, 62, 63, 75, 120, 144, 240] {
            let mut clock = FrameClock::default();
            let (mut ticks, mut wall) = (0u64, 0u128);
            // One hour of frames.
            for elapsed in frames(hz).take(hz as usize * 3_600) {
                ticks += run(&mut clock, elapsed);
                wall += elapsed.as_nanos();
                // After every frame the clock has run every whole tick that fits
                // the wall time, and holds exactly the remainder.
                assert_eq!(u128::from(ticks), wall / 16_000_000, "{hz} Hz");
                assert_eq!(clock.lag.as_nanos(), wall % 16_000_000, "{hz} Hz");
            }
            assert_eq!(wall, 3_600_000_000_000);
            assert_eq!(ticks, 225_000, "{hz} Hz");
            assert_eq!(elapsed_ticks(ticks), Duration::from_secs(3_600));
            assert_eq!(clock.paused, Duration::ZERO);
            assert_eq!(clock.debt(), 0);
        }
    }

    #[test]
    fn one_frame_of_exactly_one_tick_runs_one_tick() {
        let mut clock = FrameClock::default();
        for _ in 0..1_000_000 {
            assert_eq!(run(&mut clock, TICK_DURATION), 1);
        }
        assert_eq!(clock.lag, Duration::ZERO);
        assert_eq!(clock.alpha(), 0.0);
    }

    #[test]
    fn short_hitch_is_caught_up_four_ticks_per_frame() {
        let mut clock = FrameClock::default();
        // 100 ms = 6 ticks and 4 ms over. The first frame runs the cap, the
        // next one the rest, and the remainder stays for later.
        assert_eq!(run(&mut clock, Duration::from_millis(100)), 4);
        assert_eq!(clock.debt(), 2);
        assert_eq!(run(&mut clock, Duration::ZERO), 2);
        assert_eq!(clock.debt(), 0);
        assert_eq!(clock.lag, Duration::from_millis(4));
        assert_eq!(clock.until_tick(), Duration::from_millis(12));
        assert_eq!(clock.alpha(), 0.25);
        assert_eq!(clock.paused, Duration::ZERO);
        // A hitch up to the cap of 12 ticks (192 ms) loses no time at all.
        let mut clock = FrameClock::default();
        let mut ticks = run(&mut clock, Duration::from_millis(16 * 12));
        while clock.debt() > 0 {
            ticks += run(&mut clock, Duration::ZERO);
        }
        assert_eq!(ticks, 12);
        assert_eq!(clock.paused, Duration::ZERO);
        assert_eq!(clock.lag, Duration::ZERO);
    }

    #[test]
    fn long_hitch_pauses_the_clock_beyond_three_batches() {
        let mut clock = FrameClock::default();
        run(&mut clock, Duration::from_millis(5));
        // A 1 s stall: the stored lag, remainder included, is capped at 12
        // ticks (192 ms); the rest is reported as paused, so the simulation
        // never races to catch up.
        let mut per_frame = vec![run(&mut clock, Duration::from_secs(1))];
        while clock.debt() > 0 {
            per_frame.push(run(&mut clock, Duration::ZERO));
        }
        assert_eq!(per_frame, [4, 4, 4]);
        assert_eq!(clock.lag, Duration::ZERO);
        assert_eq!(clock.paused, Duration::from_millis(1_005 - 192));
        // Ticks run plus time paused plus the remainder is all the wall time.
        assert_eq!(
            elapsed_ticks(12) + clock.paused + clock.lag,
            Duration::from_millis(1_005)
        );
        // Afterwards the clock keeps exact time again.
        assert_eq!(run(&mut clock, Duration::from_millis(15)), 0);
        assert_eq!(run(&mut clock, Duration::from_millis(1)), 1);
        assert_eq!(clock.lag, Duration::ZERO);
        assert_eq!(clock.paused, Duration::from_millis(813));
    }

    #[test]
    fn simulation_time_counts_whole_ticks() {
        let mut time = SimulationTime::new();
        for _ in 0..62_500 {
            time.tick_count += run(&mut time.clock, TICK_DURATION);
        }
        assert_eq!(time.tick_count(), 62_500);
        assert_eq!(time.total_time(), Duration::from_secs(1_000));
    }
}
