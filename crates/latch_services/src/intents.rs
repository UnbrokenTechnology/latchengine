//! One resolved goal per actor, component and simulation tick.
use latch_core::{
    ecs::{Component, ComponentId, Entity},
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

// Edits to a bound slot target the next observed actor. Do not mix them
// into the previous owner's policy until we know whether it survived.
#[derive(Clone)]
enum Edit<T> {
    Possess(Option<Rc<dyn Source<T>>>),
    Schedule(u64, Rc<dyn Source<T>>),
    Record(Option<Recording<T>>),
}

/// A slot starts waiting. Once it sees an owned actor, the generation is
/// part of its identity, even if a replacement gets the same key this tick.
#[derive(Clone, Default)]
struct Slot<T> {
    owner: Option<Entity>,
    current: Option<Rc<dyn Source<T>>>,
    scheduled: BTreeMap<u64, Rc<dyn Source<T>>>,
    tape: Option<Recording<T>>,
    sampled: Option<T>,
    edits: Vec<Edit<T>>,
}
impl<T: Intent> Slot<T> {
    fn edit(&mut self, edit: Edit<T>) {
        if self.owner.is_some() {
            self.edits.push(edit);
        } else {
            self.apply(edit);
        }
    }

    fn apply(&mut self, edit: Edit<T>) {
        match edit {
            Edit::Possess(source) => self.current = source,
            Edit::Schedule(at, source) => {
                self.scheduled.insert(at, source);
            }
            Edit::Record(tape) => self.tape = tape,
        }
    }
}

// Erase only the intent type at the map boundary. A slot owns *all* of
// its callbacks so removing one entry drops even distant future changes.
trait Route: std::any::Any {
    fn copy_route(&self) -> Box<dyn Route>;
    fn reconcile(&mut self, key: Key, state: &Simulation, changed_world: bool) -> bool;
    fn sample(&mut self, key: Key, state: &Simulation, inputs: &mut TickInputs);
    fn finish(&mut self, key: Key, tick: u64, state: &Simulation) -> bool;
}
impl<T: Intent> Route for Slot<T> {
    fn copy_route(&self) -> Box<dyn Route> {
        Box::new(self.clone())
    }
    fn reconcile(&mut self, key: Key, state: &Simulation, changed_world: bool) -> bool {
        let entity = state.local_entity(key);
        if let Some(old) = self.owner {
            let survived = if changed_world {
                entity.is_some_and(|e| state.was_restored(e))
            } else {
                entity == Some(old)
            };
            if !survived {
                if self.edits.is_empty() {
                    return false;
                }
                self.current = None;
                self.scheduled.clear();
                self.tape = None;
            }
        }
        self.owner = entity;
        for edit in std::mem::take(&mut self.edits) {
            self.apply(edit);
        }
        true
    }
    fn sample(&mut self, key: Key, state: &Simulation, inputs: &mut TickInputs) {
        if self.owner.is_none() {
            return;
        }
        // A change that came due before the first spawn applies on arrival.
        while self
            .scheduled
            .first_key_value()
            .is_some_and(|(&at, _)| at <= state.tick_number())
        {
            self.current = self.scheduled.pop_first().map(|(_, source)| source);
        }
        self.sampled = None;
        inputs.set_if_absent(key, || {
            let goal = self
                .current
                .as_ref()
                .map_or_else(T::default, |s| s.intent(key, state));
            if self.tape.is_some() {
                self.sampled = Some(goal);
            }
            goal
        });
    }
    fn finish(&mut self, key: Key, tick: u64, state: &Simulation) -> bool {
        let entity = state.local_entity(key);
        if self.owner.is_none() {
            // A spawn command runs after systems. Its first input is next tick.
            self.owner = entity;
            return true;
        }
        let alive = self.owner == entity;
        if let Some(tape) = &self.tape {
            // Keep the final source decision even when the actor died. An
            // explicit core override can be observed only on a surviving row.
            let goal = self
                .sampled
                .take()
                .or_else(|| if alive { state.get::<T>(key) } else { None });
            if let Some(goal) = goal {
                tape.0.borrow_mut().set(tick, goal);
            }
        }
        alive
    }
}

/// In-process rollback point. Retaining it keeps the captured callbacks
/// alive. It does not rewind device, packet or other external state.
pub struct Checkpoint {
    snapshot: latch_core::scheduler::Snapshot,
    routes: Routes,
}

type Routes = BTreeMap<(Key, ComponentId), Box<dyn Route>>;
fn copy_routes(routes: &Routes) -> Routes {
    routes
        .iter()
        .map(|(&id, slot)| (id, slot.copy_route()))
        .collect()
}

/// One live or waiting slot per actor and intent type. Scheduled changes
/// win over immediate assignments at the same boundary.
#[derive(Default)]
pub struct Sources {
    world: Option<(u64, u64)>,
    routes: Routes,
}
impl Sources {
    fn slot<T: Intent>(&mut self, actor: Key) -> &mut Slot<T> {
        let route = self
            .routes
            .entry((actor, T::id()))
            .or_insert_with(|| Box::<Slot<T>>::default());
        (route.as_mut() as &mut dyn std::any::Any)
            .downcast_mut()
            .expect("component ID must identify one intent type")
    }
    /// Live and pre-spawn slots, excluding any explicitly retained checkpoints.
    pub fn slot_count(&self) -> usize {
        self.routes.len()
    }

    /// Cancel a reservation or forget all assignments and recorders for a key.
    /// Use release instead to keep writing neutral goals to a live actor.
    pub fn forget(&mut self, actor: Key) {
        self.routes.retain(|(key, _), _| *key != actor);
    }

    pub fn save(&self, game: &Game) -> Checkpoint {
        let state = game.simulation();
        let mut routes = copy_routes(&self.routes);
        let changed = self.world != Some(state.local_world_id());
        routes.retain(|&(actor, _), slot| slot.reconcile(actor, state, changed));
        Checkpoint {
            snapshot: state.save(),
            routes,
        }
    }
    pub fn restore(&mut self, game: &mut Game, saved: &Checkpoint) -> Result<(), SimError> {
        game.restore(&saved.snapshot)?;
        self.routes = copy_routes(&saved.routes);
        // Both restore paths rebind at the next sample, before invoking sources.
        self.world = None;
        Ok(())
    }

    pub fn possess<T: Intent>(&mut self, actor: Key, source: impl Source<T>) {
        self.slot::<T>(actor)
            .edit(Edit::Possess(Some(Rc::new(source))));
    }
    pub fn possess_at<T: Intent>(&mut self, tick: u64, actor: Key, source: impl Source<T>) {
        self.slot::<T>(actor)
            .edit(Edit::Schedule(tick, Rc::new(source)));
    }
    pub fn release<T: Intent>(&mut self, actor: Key) {
        self.slot::<T>(actor).edit(Edit::Possess(None));
    }
    pub fn record<T: Intent>(&mut self, actor: Key) -> Recording<T> {
        let tape = Recording::default();
        self.slot::<T>(actor).edit(Edit::Record(Some(tape.clone())));
        tape
    }
    pub fn stop_recording<T: Intent>(&mut self, actor: Key) {
        if self.routes.contains_key(&(actor, T::id())) {
            self.slot::<T>(actor).edit(Edit::Record(None));
        }
    }

    fn sample(&mut self, state: &Simulation, inputs: &mut TickInputs) {
        let world = state.local_world_id();
        let changed = self.world.replace(world) != Some(world);
        self.routes.retain(|&(actor, _), slot| {
            if !slot.reconcile(actor, state, changed) {
                return false;
            }
            slot.sample(actor, state, inputs);
            true
        });
    }
    fn finish(&mut self, tick: u64, state: &Simulation) {
        self.routes
            .retain(|&(actor, _), slot| slot.finish(actor, tick, state));
    }

    /// Publish local samples once per actual tick, including catch-up ticks.
    pub fn advance(
        &mut self,
        game: &mut Game,
        elapsed: std::time::Duration,
        mut publish: impl FnMut(),
        mut observe: impl FnMut(u64, &Simulation),
    ) -> Result<(), SimError> {
        // Game calls the two hooks sequentially for each step.
        let routes = RefCell::new(self);
        game.advance_with_input(
            elapsed,
            |state, inputs| {
                publish();
                routes.borrow_mut().sample(state, inputs);
            },
            |id, state| {
                routes.borrow_mut().finish(id, state);
                observe(id, state);
            },
        )?;
        Ok(())
    }
    pub fn step(&mut self, game: &mut Game) -> Result<(), SimError> {
        let id = game.next_tick();
        game.step_with(|state, inputs| self.sample(state, inputs))?;
        self.finish(id, game.simulation());
        Ok(())
    }
}
