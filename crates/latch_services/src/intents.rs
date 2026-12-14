//! One resolved goal per actor, component and simulation tick.
use latch_core::{
    ecs::{Component, ComponentId},
    scheduler::{SimError, Simulation, TickInputs},
    Game, Key,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// Plain data with no padding. Default means no request this tick.
pub trait Intent: Component + Copy + Default + 'static {}

/// Read the state before this tick's inputs. AI must be a pure function
/// of this state, the actor and immutable configuration.
pub trait Source<T: Intent>: 'static {
    fn intent(&self, actor: Key, state: &Simulation) -> T;
}

impl<T: Intent, F: Fn(Key, &Simulation) -> T + 'static> Source<T> for F {
    fn intent(&self, actor: Key, state: &Simulation) -> T {
        self(actor, state)
    }
}

/// Give closures parameter types without requiring annotations at call sites.
pub fn ai<T: Intent>(decide: impl Fn(Key, &Simulation) -> T + 'static) -> impl Source<T> {
    decide
}

/// Absolute tick numbers. A gap is idle.
#[derive(Default, Clone)]
pub struct Timeline<T>(BTreeMap<u64, T>);
impl<T: Intent> Timeline<T> {
    pub fn set(&mut self, tick: u64, goal: T) {
        self.0.insert(tick, goal);
    }
}
impl<T: Intent> Source<T> for Timeline<T> {
    fn intent(&self, _: Key, state: &Simulation) -> T {
        self.0
            .get(&state.tick_number())
            .copied()
            .unwrap_or_default()
    }
}

/// A recording can be played back as a source, including across a restore.
#[derive(Clone, Default)]
pub struct Recording<T>(Rc<RefCell<Timeline<T>>>);
impl<T: Intent> Recording<T> {
    /// Read a resolved value, for example to forward it to a peer.
    pub fn get(&self, tick: u64) -> Option<T> {
        self.0.borrow().0.get(&tick).copied()
    }
    pub fn snapshot(&self) -> Timeline<T> {
        self.0.borrow().clone()
    }
}
impl<T: Intent> Source<T> for Recording<T> {
    fn intent(&self, k: Key, state: &Simulation) -> T {
        self.0.borrow().intent(k, state)
    }
}

/// Decode the agreed wire format before accepting any data into the ECS.
pub trait WireIntent: Intent {
    fn decode(bytes: &[u8]) -> Option<Self>;
}
#[derive(Default, Clone)]
pub struct Remote<T>(Rc<RefCell<Timeline<T>>>);
impl<T: WireIntent> Remote<T> {
    /// The last valid packet for a pending tick wins.
    pub fn receive(&self, tick: u64, bytes: &[u8]) -> Result<(), InvalidPacket> {
        let goal = T::decode(bytes).ok_or(InvalidPacket)?;
        self.0.borrow_mut().set(tick, goal);
        Ok(())
    }
}
#[derive(thiserror::Error, Debug)]
#[error("invalid intent packet")]
pub struct InvalidPacket;
impl<T: WireIntent> Source<T> for Remote<T> {
    fn intent(&self, _: Key, state: &Simulation) -> T {
        let mut pending = self.0.borrow_mut();
        let tick = state.tick_number();
        while pending
            .0
            .first_key_value()
            .is_some_and(|(&id, _)| id < tick)
        {
            pending.0.pop_first();
        }
        pending.0.get(&tick).copied().unwrap_or_default()
    }
}

type Slot = (Key, ComponentId);
type Producer = Box<dyn Fn(&Simulation, &mut TickInputs)>;
type Recorder = Box<dyn Fn(u64, &Simulation)>;
/// Source identity stays outside simulated state. All assignments take effect
/// before sampling. Scheduled changes win over immediate changes at that tick.
#[derive(Default)]
pub struct Sources {
    active: BTreeMap<Slot, Producer>,
    pending: BTreeMap<u64, BTreeMap<Slot, Producer>>,
    recorders: BTreeMap<Slot, Recorder>,
}
fn producer<T: Intent>(actor: Key, source: impl Source<T>) -> Producer {
    Box::new(move |state, inputs| {
        inputs.set_if_absent(actor, || source.intent(actor, state));
    })
}
impl Sources {
    pub fn possess<T: Intent>(&mut self, actor: Key, source: impl Source<T>) {
        self.active
            .insert((actor, T::id()), producer(actor, source));
    }
    fn register<T: Intent>(&mut self, actor: Key) {
        self.active
            .entry((actor, T::id()))
            .or_insert_with(|| producer(actor, ai(|_, _| T::default())));
    }
    /// At an absolute tick, replace the active source. Until the first
    /// assignment a scheduled slot receives the neutral goal.
    pub fn possess_at<T: Intent>(&mut self, tick: u64, actor: Key, source: impl Source<T>) {
        self.register::<T>(actor);
        self.pending
            .entry(tick)
            .or_default()
            .insert((actor, T::id()), producer(actor, source));
    }
    /// Drop the current source. Keep sending neutral goals until repossessed.
    pub fn release<T: Intent>(&mut self, actor: Key) {
        self.possess(actor, ai(|_, _| T::default()));
    }
    /// Keep a handle after the client takes ownership of the game.
    pub fn record<T: Intent>(&mut self, actor: Key) -> Recording<T> {
        self.register::<T>(actor);
        let tape = Recording::<T>::default();
        let writer = tape.clone();
        self.recorders.insert(
            (actor, T::id()),
            Box::new(move |id, state| {
                if let Some(goal) = state.get::<T>(actor) {
                    writer.0.borrow_mut().set(id, goal);
                }
            }),
        );
        tape
    }
    pub fn stop_recording<T: Intent>(&mut self, actor: Key) {
        self.recorders.remove(&(actor, T::id()));
    }

    /// Publish local samples once per actual tick, including catch-up ticks.
    pub fn advance(
        &mut self,
        game: &mut Game,
        elapsed: std::time::Duration,
        mut publish: impl FnMut(),
        mut observe: impl FnMut(u64, &Simulation),
    ) -> Result<(), SimError> {
        let Self {
            active,
            pending,
            recorders,
        } = self;
        game.advance_with_input(
            elapsed,
            |state, inputs| {
                publish();
                Self::sample(active, pending, state, inputs);
            },
            |id, state| {
                Self::capture(recorders, id, state);
                observe(id, state);
            },
        )?;
        Ok(())
    }
    fn sample(
        active: &mut BTreeMap<Slot, Producer>,
        pending: &mut BTreeMap<u64, BTreeMap<Slot, Producer>>,
        state: &Simulation,
        inputs: &mut TickInputs,
    ) {
        if let Some(changes) = pending.remove(&state.tick_number()) {
            active.extend(changes);
        }
        for produce in active.values() {
            produce(state, inputs);
        }
    }
    fn capture(recorders: &BTreeMap<Slot, Recorder>, id: u64, state: &Simulation) {
        for record in recorders.values() {
            record(id, state);
        }
    }
    /// Same boundaries as the desktop client, without a view or device.
    pub fn step(&mut self, game: &mut Game) -> Result<(), SimError> {
        let id = game.next_tick();
        game.step_with(|state, inputs| {
            Self::sample(&mut self.active, &mut self.pending, state, inputs)
        })?;
        Self::capture(&self.recorders, id, game.simulation());
        Ok(())
    }
}
