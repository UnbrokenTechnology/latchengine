//! Fixed-step simulation time and presentation interpolation.

use std::time::{Duration, Instant};

pub const TICK_DURATION: Duration = Duration::from_millis(16);
/// For reporting and presentation only.
pub const TICK_RATE_HZ: f64 = 1.0 / TICK_DURATION.as_secs_f64();
pub const TICK_DURATION_SECS: f32 = TICK_DURATION.as_secs_f32();
pub const MAX_TICKS_PER_FRAME: u32 = 4;
/// Local play can recover a short hitch in at most three full batches.
/// Longer gaps pause the local clock. A network client must instead resync
/// to the authority before predicting again.
const MAX_LOCAL_LAG: Duration = TICK_DURATION.saturating_mul(3 * MAX_TICKS_PER_FRAME);

pub(crate) fn elapsed_ticks(ticks: u64) -> Duration {
    let nanos = u128::from(ticks) * TICK_DURATION.as_nanos();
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
        (self.lag.as_nanos() / TICK_DURATION.as_nanos()).min(u128::from(u64::MAX)) as u64
    }

    pub fn until_tick(&self) -> Duration {
        TICK_DURATION.saturating_sub(self.lag)
    }

    pub fn alpha(&self) -> f32 {
        self.lag.min(TICK_DURATION).as_secs_f32() / TICK_DURATION_SECS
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

/// Input event for a single tick
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickInput {
    pub tick: u64,
    pub mouse_x: f32,
    pub mouse_y: f32,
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
