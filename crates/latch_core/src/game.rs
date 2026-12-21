//! A fixed-step host shared by windowed games, headless runs and replay.
//!
//! ```
//! use latch_core::{Game, Key, Position, Velocity};
//! let mut game = Game::new();
//! let player = Key(1);
//! game.spawn_mover(player, Velocity::metres_per_second(2.5, 0.0, 0.0)?)?;
//! game.step()?;
//! assert_eq!(game.get::<Position>(player).unwrap().x, 4_000);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::ecs::{Component, EntityBuilder};
use crate::scheduler::{Key, Schedule, SimError, Simulation, Snapshot, System, TickInputs};
use crate::time::FrameClock;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// A simulation plane through the origin, named for its normal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

/// World coordinates in units of 10 micrometers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Position {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
crate::define_component!(Position { x, y, z }, "latch.Position");

/// Displacement per 16 ms tick in the same units as Position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Velocity {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
crate::define_component!(Velocity { x, y, z }, "latch.Velocity");

impl Velocity {
    /// Low-level displacement in integer units per tick.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }
}

/// Free movement without collision. Include once in a custom schedule if desired.
pub fn movement() -> System {
    System::new("movement")
        .reads::<Velocity>()
        .writes::<Position>()
        .each(|rows| {
            for (p, v) in rows
                .write::<Position>()?
                .iter_mut()
                .zip(rows.read::<Velocity>()?)
            {
                p.x = p.x.saturating_add(v.x);
                p.y = p.y.saturating_add(v.y);
                p.z = p.z.saturating_add(v.z);
            }
            Ok(())
        })
}

/// Wall-clock cost of the most recent 256 ticks. Zero before the first tick.
#[derive(Debug, Default, Clone, Copy)]
pub struct Timing {
    pub samples: usize,
    pub median: Duration,
    pub p95: Duration,
    pub p99: Duration,
    pub worst: Duration,
    /// Whole steps still due after the last frame, excluding the fractional step.
    pub debt_ticks: u64,
    /// Wall time left out of local play since construction or restore.
    pub paused: Duration,
}

const HISTORY: usize = 256;

/// A local simulation, its pending inputs and its frame clock.
pub struct Game {
    simulation: Simulation,
    clock: FrameClock,
    inputs: BTreeMap<u64, TickInputs>,
    costs: VecDeque<Duration>,
}

impl Default for Game {
    fn default() -> Self {
        Self::new()
    }
}

impl Game {
    /// Free movers, character control and solid level physics, with seed zero.
    pub fn new() -> Self {
        let schedule = Schedule::build(vec![
            crate::feedback::pickups(),
            crate::feedback::returns(),
            crate::character::return_after_fall(),
            crate::character::controller(),
            crate::level::movement(),
        ])
        .expect("built-in movement schedule");
        Self::from_simulation(Simulation::new(schedule, 0))
    }

    /// Bring a custom schedule, seed or page budget.
    pub fn from_simulation(simulation: Simulation) -> Self {
        Self {
            simulation,
            clock: FrameClock::default(),
            inputs: BTreeMap::new(),
            costs: VecDeque::with_capacity(HISTORY),
        }
    }

    pub fn lock_axis(&mut self, axis: Axis) {
        self.simulation.lock_axis(axis);
    }

    pub fn simulation(&self) -> &Simulation {
        &self.simulation
    }

    pub fn spawn(&mut self, key: Key, entity: EntityBuilder) -> Result<(), SimError> {
        self.simulation.spawn(key, entity)
    }

    /// Start at the origin. The key identifies this entity across replay.
    pub fn spawn_mover(&mut self, key: Key, velocity: Velocity) -> Result<(), SimError> {
        self.spawn(
            key,
            EntityBuilder::new()
                .with(Position::default())
                .with(velocity),
        )
    }

    pub fn get<T: Component + Copy>(&self, key: Key) -> Option<T> {
        self.simulation.get(key)
    }

    /// The next tick to execute, starting at zero.
    pub fn next_tick(&self) -> u64 {
        self.simulation.tick_number()
    }

    pub fn simulated_time(&self) -> Duration {
        crate::time::elapsed_ticks(self.next_tick())
    }

    /// Set a component at the next tick boundary. Values persist until changed.
    pub fn input<T: Component + Copy>(&mut self, key: Key, value: T) {
        self.inputs
            .entry(self.next_tick())
            .or_default()
            .set(key, value);
    }

    /// Queue recorded commands. Past ticks require a restore first.
    /// The last value for the same entity and component at a tick wins.
    pub fn inputs_at(&mut self, tick: u64) -> Result<&mut TickInputs, PastTick> {
        let next = self.next_tick();
        if tick < next {
            return Err(PastTick { tick, next });
        }
        Ok(self.inputs.entry(tick).or_default())
    }

    /// Execute exactly one tick independent of frame pacing. As for Simulation,
    /// restore a snapshot after a failed tick before continuing.
    pub fn step(&mut self) -> Result<(), SimError> {
        self.step_with(|_, _| {})
    }

    pub fn step_with(
        &mut self,
        sample: impl FnOnce(&Simulation, &mut TickInputs),
    ) -> Result<(), SimError> {
        let start = Instant::now();
        let mut commands = self.inputs.remove(&self.next_tick()).unwrap_or_default();
        sample(&self.simulation, &mut commands);
        self.simulation.tick(&commands)?;
        if self.costs.len() == HISTORY {
            self.costs.pop_front();
        }
        self.costs.push_back(start.elapsed());
        Ok(())
    }

    /// Feed elapsed wall time once per frame. Keep up to three batches of four steps.
    pub fn advance(&mut self, elapsed: Duration) -> Result<u32, SimError> {
        self.advance_with(elapsed, |_, _| {})
    }

    /// Observe the completed tick ID and state before the next catch-up step.
    /// Hashing and other observer work are excluded from the tick timings.
    pub fn advance_with(
        &mut self,
        elapsed: Duration,
        after_tick: impl FnMut(u64, &Simulation),
    ) -> Result<u32, SimError> {
        self.advance_with_input(elapsed, |_, _| {}, after_tick)
    }

    /// Sample live input once per actual step, including catch-up steps.
    pub fn advance_with_input(
        &mut self,
        elapsed: Duration,
        mut before_tick: impl FnMut(&Simulation, &mut TickInputs),
        mut after_tick: impl FnMut(u64, &Simulation),
    ) -> Result<u32, SimError> {
        let count = self.clock.add(elapsed);
        for _ in 0..count {
            let id = self.next_tick();
            self.step_with(&mut before_tick)?;
            self.clock.consume();
            after_tick(id, &self.simulation);
        }
        Ok(count)
    }

    /// Wake a live host at the next tick even on a slower display.
    pub fn time_until_tick(&self) -> Duration {
        self.clock.until_tick()
    }

    pub fn interpolation_alpha(&self) -> f32 {
        self.clock.alpha()
    }

    /// Restore a tick boundary. Requeue recorded commands from this tick on.
    /// Wall time, timing history and speculative input do not survive a rewind.
    pub fn restore(&mut self, snapshot: &Snapshot) -> Result<(), SimError> {
        self.simulation.restore(snapshot)?;
        self.clock = FrameClock::default();
        self.inputs.clear();
        self.costs.clear();
        Ok(())
    }

    /// Nearest-rank percentiles, sorted on demand only.
    pub fn timing(&self) -> Timing {
        let mut times: Vec<_> = self.costs.iter().copied().collect();
        times.sort_unstable();
        let samples = times.len();
        let percentile = |p: usize| {
            if samples == 0 {
                Duration::ZERO
            } else {
                times[(p * samples).div_ceil(100) - 1]
            }
        };
        Timing {
            samples,
            median: percentile(50),
            p95: percentile(95),
            p99: percentile(99),
            worst: percentile(100),
            debt_ticks: self.clock.debt(),
            paused: self.clock.paused,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("input tick {tick} has already run (next tick {next}); restore before replaying it")]
pub struct PastTick {
    pub tick: u64,
    pub next: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_uses_nearest_rank_even_when_samples_arrive_out_of_order() {
        let mut game = Game::new();
        assert_eq!(game.timing().worst, Duration::ZERO);
        game.costs
            .extend((1..=100).rev().map(Duration::from_micros));
        let timing = game.timing();
        assert_eq!(timing.median, Duration::from_micros(50));
        assert_eq!(timing.p95, Duration::from_micros(95));
        assert_eq!(timing.p99, Duration::from_micros(99));
        assert_eq!(timing.worst, Duration::from_micros(100));
    }
}
