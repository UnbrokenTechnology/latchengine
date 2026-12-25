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
use crate::scheduler::{
    EntityRecord, History, Key, Neighbours, Proposal, Schedule, SimError, Simulation, Snapshot,
    StateFrame, System, TickInputs,
};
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

/// What rollback did since construction or the last `restore`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Rollbacks {
    /// Times the game went back to an earlier tick and ran forward again.
    pub count: u64,
    /// Ticks run again, over all of them.
    pub ticks_rerun: u64,
    /// The most ticks run again in one of them.
    pub deepest: u64,
    /// Inputs refused because their tick had left the window.
    pub refused: u64,
}

/// A local simulation, its inputs by tick, the last 16 ticks of state and
/// its frame clock.
///
/// An input for a tick that already ran is not an error while that tick is
/// one of the last [`ROLLBACK_TICKS`](crate::scheduler::ROLLBACK_TICKS): the game goes back to the start of
/// that tick, applies it and runs forward to the present again, before the
/// next step. The result is the state the game would have had if the input
/// had been there on time. An input for an older tick is refused
/// ([`PastTick`]): see `docs/rollback.md`.
pub struct Game {
    simulation: Simulation,
    clock: FrameClock,
    /// Given inputs: the queue for coming ticks and the log of the window.
    inputs: BTreeMap<u64, TickInputs>,
    /// Entities added between ticks, by the tick they were added before.
    spawns: BTreeMap<u64, Vec<EntityRecord>>,
    history: History,
    rerun_from: Option<u64>,
    /// As `rerun_from`, asked for after the servers agreed: for the next
    /// time they do.
    rerun_later: Option<u64>,
    rollbacks: Rollbacks,
    neighbours: Option<Box<dyn Neighbours>>,
    /// With neighbours: inputs given here that the others do not know yet.
    given: BTreeMap<u64, TickInputs>,
    /// With neighbours: inputs given here that the others know. For an
    /// entity owned here they count before what other servers gave.
    own: BTreeMap<u64, TickInputs>,
    /// What the servers said last, for its memory.
    proposals: Vec<Proposal>,
    /// Have the servers agreed on what comes before the next tick?
    agreed: bool,
    spent: Duration,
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
            spawns: BTreeMap::new(),
            history: History::new(),
            rerun_from: None,
            rerun_later: None,
            rollbacks: Rollbacks::default(),
            neighbours: None,
            given: BTreeMap::new(),
            own: BTreeMap::new(),
            proposals: Vec::new(),
            agreed: false,
            spent: Duration::ZERO,
            costs: VecDeque::with_capacity(HISTORY),
        }
    }

    pub fn lock_axis(&mut self, axis: Axis) {
        self.simulation.lock_axis(axis);
    }

    /// Run as one of several servers that share a world
    /// (`docs/border-exchange.md`). From now on each step waits for the
    /// others, so each game needs its own thread, and only `step` and its
    /// variants run ticks. An input may be given to any of the servers. All
    /// must join at the same tick, with the same seed and schedule.
    pub fn join(&mut self, neighbours: impl Neighbours + 'static) {
        self.neighbours = Some(Box::new(neighbours));
        self.agreed = false;
    }

    /// Stop being one of several servers. The others are told by their next
    /// step; the entities owned here stay here.
    pub fn leave(&mut self) -> Result<(), SimError> {
        if self.neighbours.take().is_some() {
            let own = std::mem::take(&mut self.own);
            for (tick, inputs) in own.into_iter().chain(std::mem::take(&mut self.given)) {
                self.inputs.entry(tick).or_default().merge(&inputs);
            }
            let later = self.rerun_later.take();
            self.rerun_from = self.rerun_from.into_iter().chain(later).min();
            self.simulation.set_ghosts(&[])?;
            self.simulation.set_copy_margin(None);
        }
        Ok(())
    }

    /// Tell the other servers what came in late here and learn what came in
    /// late there, once per new tick. Afterwards `pending_rerun` is the same
    /// on every server. `step` does this itself; call it before only to
    /// prepare for ticks run again. Without neighbours it does nothing.
    pub fn agree(&mut self) -> Result<(), SimError> {
        let Some(neighbours) = &mut self.neighbours else {
            return Ok(());
        };
        if self.agreed {
            return Ok(());
        }
        let tick = self.simulation.tick_number();
        let oldest = self.history.oldest().unwrap_or(tick);
        let mut inputs = std::mem::take(&mut self.given);
        // An input given between `agree` and `step` can be too old by now.
        let open = inputs.split_off(&oldest);
        self.rollbacks.refused += inputs.values().map(|i| i.len() as u64).sum::<u64>();
        for (at, inputs) in &open {
            self.own.entry(*at).or_default().merge(inputs);
        }
        let late = open.keys().next().copied().filter(|&t| t < tick);
        let later = self.rerun_later.take().filter(|&t| t >= oldest);
        let mine = Proposal {
            tick,
            seed: self.simulation.seed(),
            oldest,
            rerun_from: self.rerun_from.into_iter().chain(late).chain(later).min(),
            inputs: open,
        };
        let start = Instant::now();
        let mut proposals = std::mem::take(&mut self.proposals);
        proposals.clear();
        neighbours.agree(mine, &mut proposals)?;
        self.spent += start.elapsed();
        for proposal in &proposals {
            let theirs = (proposal.tick, proposal.seed, proposal.oldest);
            if theirs != (tick, self.simulation.seed(), oldest) {
                return Err(SimError::OutOfStep {
                    reason: format!(
                        "(tick, seed, oldest tick held) is {:?} here and {theirs:?} there",
                        (tick, self.simulation.seed(), oldest)
                    ),
                });
            }
            // The same order everywhere: of two values for one component
            // at one tick, every server keeps the same one. The entity's
            // owner puts its own first when the tick runs.
            for (at, inputs) in &proposal.inputs {
                self.inputs.entry(*at).or_default().merge(inputs);
            }
            if let Some(from) = proposal.rerun_from {
                self.rerun_from = Some(self.rerun_from.map_or(from, |t| t.min(from)));
            }
        }
        self.proposals = proposals;
        self.agreed = true;
        Ok(())
    }

    /// Where inputs from outside go: straight into the log, or first to the
    /// other servers.
    fn given_at(&mut self, tick: u64) -> &mut TickInputs {
        let log = match self.neighbours {
            Some(_) => &mut self.given,
            None => &mut self.inputs,
        };
        log.entry(tick).or_default()
    }

    pub fn simulation(&self) -> &Simulation {
        &self.simulation
    }

    /// Add an entity before the next tick. The game remembers it for as
    /// long as that tick can be run again.
    pub fn spawn(&mut self, key: Key, entity: EntityBuilder) -> Result<(), SimError> {
        self.simulation.spawn(key, entity)?;
        if let Some(record) = self.simulation.record(key) {
            self.spawns
                .entry(self.next_tick())
                .or_default()
                .push(record);
        }
        Ok(())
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
        self.given_at(self.next_tick()).set(key, value);
    }

    /// The inputs of `tick`, to add to. The last value for the same entity
    /// and component at a tick wins.
    ///
    /// `tick` may be one of the last 16 ticks that already
    /// ran: the game then runs again from that tick before its next step.
    /// An older tick is refused, and nothing changes.
    pub fn inputs_at(&mut self, tick: u64) -> Result<&mut TickInputs, PastTick> {
        self.rerun_from(tick)?;
        Ok(self.given_at(tick))
    }

    /// Set a component at the start of `tick`, as [`inputs_at`](Self::inputs_at).
    pub fn input_at<T: Component + Copy>(
        &mut self,
        tick: u64,
        key: Key,
        value: T,
    ) -> Result<(), PastTick> {
        self.inputs_at(tick)?.set(key, value);
        Ok(())
    }

    /// Say that what a tick's sampler answers for `tick` has changed (a
    /// late packet in a source the sampler reads). The game runs again from
    /// `tick` before its next step. Nothing to do for a tick still to come.
    pub fn rerun_from(&mut self, tick: u64) -> Result<(), PastTick> {
        let next = self.next_tick();
        if tick >= next {
            return Ok(());
        }
        if !self.history.holds(tick) {
            self.rollbacks.refused += 1;
            return Err(PastTick {
                tick,
                next,
                oldest: self.history.oldest(),
            });
        }
        // Once the servers have agreed, going back alone would leave the
        // others behind: ask them the next time.
        let from = if self.neighbours.is_some() && self.agreed {
            &mut self.rerun_later
        } else {
            &mut self.rerun_from
        };
        *from = Some(from.map_or(tick, |t| t.min(tick)));
        Ok(())
    }

    /// The tick the game will run again from at its next step, if any.
    pub fn pending_rerun(&self) -> Option<u64> {
        self.rerun_from
    }

    /// The oldest tick an input is still accepted for.
    pub fn oldest_open_tick(&self) -> u64 {
        self.history.oldest().unwrap_or(self.next_tick())
    }

    pub fn rollbacks(&self) -> Rollbacks {
        self.rollbacks
    }

    /// The kept start-of-tick states (for their size).
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The state the game is in now with the events of its last tick, for a
    /// client to show. It shares its columns with the rollback history, so
    /// publishing after every step copies nothing twice.
    pub fn publish(&mut self) -> StateFrame {
        let start = Instant::now();
        let frame = self.history.publish(&self.simulation);
        self.spent += start.elapsed();
        frame
    }

    /// Execute exactly one tick independent of frame pacing. As for Simulation,
    /// restore a snapshot after a failed tick before continuing.
    pub fn step(&mut self) -> Result<(), SimError> {
        self.step_with(|_, _| {})
    }

    /// `sample` adds to the inputs of the tick about to run. After a late
    /// input it is asked again for every tick run again, oldest first, with
    /// the state of that tick: it must answer from the state, the tick
    /// number and values it kept for that tick, never from a device as it
    /// is now. (`latch_net::intents::Sources` keeps device samples.)
    pub fn step_with(
        &mut self,
        sample: impl FnMut(&Simulation, &mut TickInputs),
    ) -> Result<(), SimError> {
        self.step_observed(sample, |_, _| {})
    }

    /// As `step_with`; `after_tick` sees every completed tick, the ticks
    /// run again included, in order.
    pub fn step_observed(
        &mut self,
        mut sample: impl FnMut(&Simulation, &mut TickInputs),
        mut after_tick: impl FnMut(u64, &Simulation),
    ) -> Result<(), SimError> {
        self.agree()?;
        self.settle(&mut sample, &mut after_tick)?;
        let id = self.next_tick();
        self.run_tick(&mut sample)?;
        self.agreed = false;
        self.count_cost();
        after_tick(id, &self.simulation);
        Ok(())
    }

    /// Go back to the tick of the oldest late input and run forward to the
    /// present again. Entities added between ticks are added again at the
    /// same tick boundary.
    fn settle(
        &mut self,
        sample: &mut dyn FnMut(&Simulation, &mut TickInputs),
        after_tick: &mut dyn FnMut(u64, &Simulation),
    ) -> Result<(), SimError> {
        let Some(from) = self.rerun_from.take() else {
            return Ok(());
        };
        let present = self.next_tick();
        if from >= present {
            return Ok(());
        }
        let start = Instant::now();
        self.history.rewind(&mut self.simulation, from)?;
        self.spent += start.elapsed();
        self.rollbacks.count += 1;
        self.rollbacks.ticks_rerun += present - from;
        self.rollbacks.deepest = self.rollbacks.deepest.max(present - from);
        while self.next_tick() < present {
            let id = self.next_tick();
            if id > from {
                self.spawn_again(id)?;
            }
            self.run_tick(sample)?;
            after_tick(id, &self.simulation);
        }
        self.spawn_again(present)
    }

    fn spawn_again(&mut self, tick: u64) -> Result<(), SimError> {
        for record in self.spawns.get(&tick).into_iter().flatten() {
            self.simulation.insert(record)?;
        }
        Ok(())
    }

    /// Keep the state, take the given inputs, ask the sampler, tick.
    fn run_tick(
        &mut self,
        sample: &mut dyn FnMut(&Simulation, &mut TickInputs),
    ) -> Result<(), SimError> {
        let start = Instant::now();
        let tick = self.next_tick();
        if let Some(neighbours) = &mut self.neighbours {
            neighbours.exchange(&mut self.simulation)?;
        }
        self.history.record(&self.simulation);
        let mut commands = self.inputs.get(&tick).cloned().unwrap_or_default();
        if let Some(own) = self.own.get(&tick) {
            for key in own.keys().filter(|&key| self.simulation.contains(key)) {
                commands.merge_entity(own, key);
            }
        }
        sample(&self.simulation, &mut commands);
        if let Some(neighbours) = &mut self.neighbours {
            // Only an entity's owner may sample for it: the others would see
            // a copy that differs from it.
            commands.keep_only(|key| self.simulation.contains(key));
            if let Some(log) = self.inputs.get(&tick) {
                commands.merge_missing(log);
            }
            neighbours.share_inputs(&self.simulation, &mut commands)?;
        }
        self.simulation.tick(&commands)?;
        // What can no longer be run again needs no log.
        let oldest = self.history.oldest().unwrap_or(tick);
        for log in [&mut self.inputs, &mut self.own] {
            while log.first_key_value().is_some_and(|(&t, _)| t < oldest) {
                log.pop_first();
            }
        }
        while self
            .spawns
            .first_key_value()
            .is_some_and(|(&t, _)| t < oldest)
        {
            self.spawns.pop_first();
        }
        self.spent += start.elapsed();
        Ok(())
    }

    /// One timing sample per new tick: the tick, keeping its state, and
    /// any ticks run again before it.
    fn count_cost(&mut self) {
        if self.costs.len() == HISTORY {
            self.costs.pop_front();
        }
        let waited = match &mut self.neighbours {
            Some(neighbours) => neighbours.take_waited(),
            None => Duration::ZERO,
        };
        let spent = std::mem::take(&mut self.spent);
        self.costs.push_back(spent.saturating_sub(waited));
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
    /// Late inputs are settled first, also when no step is due: both
    /// closures then see the ticks run again (see `step_with`). The
    /// returned count is of new ticks only.
    pub fn advance_with_input(
        &mut self,
        elapsed: Duration,
        mut before_tick: impl FnMut(&Simulation, &mut TickInputs),
        mut after_tick: impl FnMut(u64, &Simulation),
    ) -> Result<u32, SimError> {
        if self.neighbours.is_some() {
            return Err(SimError::AdvanceWithNeighbours);
        }
        let count = self.clock.add(elapsed);
        self.settle(&mut before_tick, &mut after_tick)?;
        for _ in 0..count {
            let id = self.next_tick();
            self.run_tick(&mut before_tick)?;
            self.count_cost();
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
    /// Wall time, timing history, speculative input and the rollback
    /// history do not survive: inputs for ticks before this one are refused.
    /// With neighbours, restore every server to the same tick.
    pub fn restore(&mut self, snapshot: &Snapshot) -> Result<(), SimError> {
        self.simulation.restore(snapshot)?;
        self.clock = FrameClock::default();
        self.inputs.clear();
        self.spawns.clear();
        self.history.clear();
        self.given.clear();
        self.own.clear();
        self.agreed = false;
        self.rerun_from = None;
        self.rerun_later = None;
        self.rollbacks = Rollbacks::default();
        self.spent = Duration::ZERO;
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
#[error(
    "input tick {tick} is older than the rollback window \
     (oldest tick held {oldest:?}, next tick {next})"
)]
pub struct PastTick {
    pub tick: u64,
    pub next: u64,
    /// The oldest tick an input was still accepted for, if any is held.
    pub oldest: Option<u64>,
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
