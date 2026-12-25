//! One resolved goal per actor, component and simulation tick.
//!
//! Rollback (`docs/rollback.md`): when the game runs past ticks again after
//! a late input, every source is asked again for those ticks, except a
//! [`live`](Source::live) one, whose answers were kept. Possessions,
//! releases and recorders set between ticks are applied again at the same
//! tick boundary.
use latch_core::{
    character::Locomotion,
    ecs::{Component, ComponentId, Entity},
    scheduler::{ByTick, SimError, Simulation, TickInputs, ROLLBACK_TICKS},
    Game, Key,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Every change under these locks is a single step, so a panic elsewhere
/// leaves the value whole.
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Plain data with no padding. Default means no request this tick.
pub trait Intent: Component + Copy + Default + 'static {}

/// Read the state before this tick's inputs. AI must be a pure function
/// of this state, the actor and immutable configuration.
///
/// A source goes with its game to the thread of a server, so what it holds
/// must be `Send + Sync`: use `Arc` instead of `Rc`.
pub trait Source<T: Intent>: Send + Sync + 'static {
    fn intent(&self, actor: Key, state: &Simulation) -> T;

    /// Does the answer come from outside the game and hold only for the
    /// moment it is asked, as a keyboard or a pad does? Then say `true`:
    /// each answer is kept with its tick, and a tick run again after a
    /// rollback gets the kept answer.
    ///
    /// Say `false` when the answer follows from the state, the tick number
    /// and data stamped with a tick (AI, a script, a recording, packets):
    /// the source is then asked again with the state of the tick run again,
    /// which may differ from the first time.
    fn live(&self) -> bool;

    /// Every tick this source now answers differently for than when it was
    /// last asked (packets that came late) goes to `tell`. Asking clears
    /// them. All of them, not only the earliest: that one may be too old to
    /// run again while the others still count.
    fn revised(&self, _tell: &mut dyn FnMut(u64)) {}
}

/// A closure is a rule: a pure function of the actor and the state.
impl<T: Intent, F: Fn(Key, &Simulation) -> T + Send + Sync + 'static> Source<T> for F {
    fn intent(&self, actor: Key, state: &Simulation) -> T {
        self(actor, state)
    }
    fn live(&self) -> bool {
        false
    }
}

/// Give closures parameter types without requiring annotations at call sites.
pub fn ai<T: Intent>(
    decide: impl Fn(Key, &Simulation) -> T + Send + Sync + 'static,
) -> impl Source<T> {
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
    fn live(&self) -> bool {
        false
    }
}

/// A recording can be played back as a source, including across a restore.
#[derive(Clone, Default)]
pub struct Recording<T>(Arc<Mutex<Timeline<T>>>);
impl<T: Intent> Recording<T> {
    /// Read a resolved value, for example to forward it to a peer.
    pub fn get(&self, tick: u64) -> Option<T> {
        lock(&self.0).0.get(&tick).copied()
    }
    pub fn snapshot(&self) -> Timeline<T> {
        lock(&self.0).clone()
    }
}
impl<T: Intent> Source<T> for Recording<T> {
    fn intent(&self, k: Key, state: &Simulation) -> T {
        lock(&self.0).intent(k, state)
    }
    fn live(&self) -> bool {
        false
    }
}

/// Decode the agreed wire format before accepting any data into the ECS.
pub trait WireIntent: Intent {
    fn decode(bytes: &[u8]) -> Option<Self>;
}

impl Intent for Locomotion {}
impl WireIntent for Locomotion {
    fn decode(bytes: &[u8]) -> Option<Self> {
        Locomotion::decode(bytes)
    }
}

/// Intents of another machine, each stamped with its tick. A packet may
/// come after its tick has run: the game then runs again from that tick,
/// as long as the tick is one of the last 16. An older one changes nothing.
#[derive(Clone)]
pub struct Remote<T>(Arc<Mutex<Received<T>>>);
struct Received<T> {
    goals: ByTick<T>,
    /// The ticks that changed since `Source::revised` was asked.
    revised: ByTick<()>,
    /// The highest tick asked for: older than the window before it is dropped.
    asked: u64,
}
impl<T> Default for Remote<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Received {
            goals: ByTick::default(),
            revised: ByTick::default(),
            asked: 0,
        })))
    }
}
impl<T: WireIntent> Remote<T> {
    /// The last valid packet for a tick wins. The same goal again (a
    /// packet sent twice) changes nothing and costs no re-run.
    pub fn receive(&self, tick: u64, bytes: &[u8]) -> Result<(), InvalidPacket> {
        let goal = T::decode(bytes).ok_or(InvalidPacket)?;
        self.receive_goal(tick, goal);
        Ok(())
    }
}
impl<T: Intent> Remote<T> {
    /// As `receive`, for a goal decoded already. Does this source now
    /// answer differently for `tick`? (A tick without a packet is idle, so
    /// an idle goal that comes late changes nothing.)
    pub fn receive_goal(&self, tick: u64, goal: T) -> bool {
        let mut received = lock(&self.0);
        if tick.saturating_add(ROLLBACK_TICKS) < received.asked {
            return false; // too old to be run again: nothing would read it
        }
        let old = received.goals.insert(tick, goal).unwrap_or_default();
        let changed = !same_bytes(&old, &goal);
        if changed {
            received.revised.insert(tick, ());
        }
        changed
    }
}
/// Intents are plain data without padding, as `TickInputs` assumes too.
fn same_bytes<T: Intent>(a: &T, b: &T) -> bool {
    let bytes = |value: &T| {
        // SAFETY: `value` is a live `T` of plain data without padding, so
        // all `size_of::<T>()` bytes are initialised.
        unsafe {
            std::slice::from_raw_parts(std::ptr::from_ref(value).cast::<u8>(), size_of::<T>())
        }
    };
    bytes(a) == bytes(b)
}
#[derive(thiserror::Error, Debug)]
#[error("invalid intent packet")]
pub struct InvalidPacket;
impl<T: Intent> Source<T> for Remote<T> {
    fn intent(&self, _: Key, state: &Simulation) -> T {
        let mut received = lock(&self.0);
        let tick = state.tick_number();
        received.asked = received.asked.max(tick);
        let keep_from = received.asked.saturating_sub(ROLLBACK_TICKS);
        while received.goals.pop_before(keep_from).is_some() {}
        received.goals.get(tick).copied().unwrap_or_default()
    }
    fn live(&self) -> bool {
        false
    }
    fn revised(&self, tell: &mut dyn FnMut(u64)) {
        let revised = &mut lock(&self.0).revised;
        revised.iter().for_each(|(tick, _)| tell(tick));
        revised.clear();
    }
}

// Edits to a bound slot target the next observed actor. Do not mix them
// into the previous owner's policy until we know whether it survived.
#[derive(Clone)]
enum Edit<T> {
    Possess(Option<Arc<dyn Source<T>>>),
    Schedule(u64, Arc<dyn Source<T>>),
    Record(Option<Recording<T>>),
}

/// A slot starts waiting. Once it sees an owned actor, the generation is
/// part of its identity, even if a replacement gets the same key this tick.
#[derive(Default)]
struct Slot<T> {
    owner: Option<Entity>,
    current: Option<Arc<dyn Source<T>>>,
    scheduled: ByTick<Arc<dyn Source<T>>>,
    tape: Option<Recording<T>>,
    sampled: Option<T>,
    edits: Vec<Edit<T>>,
    /// What live sources answered, by tick. Shared by every copy of the
    /// slot: it is a log of the outside world, not state to roll back.
    kept: Arc<Mutex<ByTick<T>>>,
    /// Did anything a copy must carry change since the last copy?
    touched: bool,
}
impl<T: Intent> Slot<T> {
    fn edit(&mut self, edit: Edit<T>) {
        self.touched = true;
        if self.owner.is_some() {
            self.edits.push(edit);
        } else {
            self.apply(edit);
        }
    }

    fn apply(&mut self, edit: Edit<T>) {
        self.touched = true;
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
trait Route: std::any::Any + Send + Sync {
    fn copy_route(&self) -> Box<dyn Route>;
    /// Become a copy of `other`, a slot of the same intent type, in the
    /// memory of this one.
    fn copy_from(&mut self, other: &dyn Route);
    /// Let go of every callback and keep the memory.
    fn empty(&mut self);
    fn reconcile(&mut self, key: Key, state: &Simulation, changed_world: bool) -> bool;
    fn sample(&mut self, key: Key, state: &Simulation, inputs: &mut TickInputs, again: bool);
    fn finish(&mut self, key: Key, tick: u64, state: &Simulation) -> bool;
    fn revised(&self, tell: &mut dyn FnMut(u64));
    fn take_touched(&mut self) -> bool;
}
impl<T: Intent> Route for Slot<T> {
    fn copy_route(&self) -> Box<dyn Route> {
        let mut copy = Self::default();
        copy.copy_from(self);
        Box::new(copy)
    }
    fn copy_from(&mut self, other: &dyn Route) {
        let Self {
            owner,
            current,
            scheduled,
            tape,
            sampled,
            edits,
            kept,
            touched,
        } = (other as &dyn std::any::Any)
            .downcast_ref()
            .expect("component ID must identify one intent type");
        self.owner = *owner;
        self.current.clone_from(current);
        self.scheduled.clone_from(scheduled);
        self.tape.clone_from(tape);
        self.sampled = *sampled;
        self.edits.clone_from(edits);
        self.kept.clone_from(kept);
        self.touched = *touched;
    }
    fn empty(&mut self) {
        self.current = None;
        self.scheduled.clear();
        self.tape = None;
        self.edits.clear();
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
        self.touched |= self.owner != entity;
        self.owner = entity;
        let mut edits = std::mem::take(&mut self.edits);
        for edit in edits.drain(..) {
            self.apply(edit);
        }
        self.edits = edits;
        true
    }
    fn sample(&mut self, key: Key, state: &Simulation, inputs: &mut TickInputs, again: bool) {
        if self.owner.is_none() {
            return;
        }
        let tick = state.tick_number();
        // A change that came due before the first spawn applies on arrival.
        while let Some(source) = self.scheduled.pop_before(tick.saturating_add(1)) {
            self.current = Some(source);
            self.touched = true;
        }
        self.sampled = None;
        inputs.set_if_absent(key, || {
            let goal = match &self.current {
                None => T::default(),
                Some(source) if source.live() => {
                    let mut kept = lock(&self.kept);
                    if again {
                        kept.get(tick).copied().unwrap_or_default()
                    } else {
                        let goal = source.intent(key, state);
                        kept.insert(tick, goal);
                        let oldest = tick.saturating_sub(ROLLBACK_TICKS);
                        while kept.pop_before(oldest).is_some() {}
                        goal
                    }
                }
                Some(source) => source.intent(key, state),
            };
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
            self.touched |= entity.is_some();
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
                lock(&tape.0).set(tick, goal);
            }
        }
        alive
    }
    fn revised(&self, tell: &mut dyn FnMut(u64)) {
        if let Some(source) = &self.current {
            source.revised(tell);
        }
    }
    fn take_touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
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
/// Make `to` a copy of `from`. Nothing is allocated if both have the same
/// slots, that is, unless one came or went.
fn copy_routes_into(from: &Routes, to: &mut Routes) {
    if !from.keys().eq(to.keys()) {
        *to = copy_routes(from);
        return;
    }
    for (to, from) in to.values_mut().zip(from.values()) {
        to.copy_from(from.as_ref());
    }
}

/// One live or waiting slot per actor and intent type. Scheduled changes
/// win over immediate assignments at the same boundary.
///
/// Drive every tick of a game through `step` or `advance`: the slots as
/// they were at the start of each of the last 16 ticks are kept, with the
/// possessions, releases and recorders set at each tick boundary, so that
/// ticks run again after a late input get the sources they had.
#[derive(Default)]
pub struct Sources {
    world: Option<(u64, u64)>,
    routes: Routes,
    /// The next tick not yet sampled.
    front: u64,
    /// The slots at the start of each recent tick, oldest first. Ticks
    /// between which nothing changed share one copy.
    past: VecDeque<(u64, Arc<Routes>)>,
    /// Copies no longer in `past`, emptied, for their memory.
    spare: Vec<Arc<Routes>>,
    changed: bool,
    /// What was set between ticks, by the tick it was set before.
    set: BTreeMap<u64, Vec<Change>>,
    /// The tick the game is running again from, until the present is reached.
    again_from: Option<u64>,
}
type Change = Arc<dyn Fn(&mut Sources) + Send + Sync>;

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

    /// Do it now, and again at this tick boundary if the tick is run again.
    fn change(&mut self, change: impl Fn(&mut Sources) + Send + Sync + 'static) {
        change(self);
        self.changed = true;
        self.set
            .entry(self.front)
            .or_default()
            .push(Arc::new(change));
    }
    fn edit<T: Intent>(&mut self, actor: Key, edit: Edit<T>) {
        self.change(move |sources| sources.slot::<T>(actor).edit(edit.clone()));
    }

    /// Cancel a reservation or forget all assignments and recorders for a key.
    /// Use release instead to keep writing neutral goals to a live actor.
    pub fn forget(&mut self, actor: Key) {
        self.change(move |sources| sources.routes.retain(|(key, _), _| *key != actor));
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
        self.start_over(saved.snapshot.tick());
        Ok(())
    }
    /// A new timeline from `tick`: nothing before it can be run again.
    fn start_over(&mut self, tick: u64) {
        self.front = tick;
        while let Some((_, routes)) = self.past.pop_front() {
            self.take_back(routes);
        }
        self.set.clear();
        self.again_from = None;
        self.changed = true;
    }

    pub fn possess<T: Intent>(&mut self, actor: Key, source: impl Source<T>) {
        self.edit(
            actor,
            Edit::Possess(Some(Arc::new(source) as Arc<dyn Source<T>>)),
        );
    }
    pub fn possess_at<T: Intent>(&mut self, tick: u64, actor: Key, source: impl Source<T>) {
        self.edit(
            actor,
            Edit::Schedule(tick, Arc::new(source) as Arc<dyn Source<T>>),
        );
    }
    pub fn release<T: Intent>(&mut self, actor: Key) {
        self.edit::<T>(actor, Edit::Possess(None));
    }
    pub fn record<T: Intent>(&mut self, actor: Key) -> Recording<T> {
        let tape = Recording::default();
        self.edit(actor, Edit::Record(Some(tape.clone())));
        tape
    }
    pub fn stop_recording<T: Intent>(&mut self, actor: Key) {
        self.change(move |sources| {
            if sources.routes.contains_key(&(actor, T::id())) {
                sources.slot::<T>(actor).edit(Edit::Record(None));
            }
        });
    }

    /// Before the game steps: pass on what sources learned late, and if
    /// the game is about to run past ticks again, take the slots back to
    /// the first of them.
    fn prepare(&mut self, game: &mut Game) -> Result<(), SimError> {
        for slot in self.routes.values() {
            slot.revised(&mut |tick| {
                // An error says the tick has left the window: that packet
                // alone is refused, and `Game::rollbacks` counts it.
                let _ = game.rerun_from(tick);
            });
        }
        // Other servers may have to go back further.
        game.agree()?;
        if game.next_tick() != self.front {
            // The game was restored or stepped without these sources.
            self.start_over(game.next_tick());
        }
        let Some(from) = game.pending_rerun() else {
            return Ok(());
        };
        if let Some((_, routes)) = self.past.iter().find(|(tick, _)| *tick == from) {
            copy_routes_into(routes, &mut self.routes);
            self.world = None;
            self.changed = true;
        }
        self.again_from = Some(from);
        Ok(())
    }
    /// After the game stepped: what was set at the present tick boundary
    /// belongs to slots that were just rebuilt from an older tick.
    fn conclude(&mut self) {
        if self.again_from.take().is_some() {
            self.set_again(self.front);
        }
    }
    fn set_again(&mut self, tick: u64) {
        // A change works on the slots and never on this list.
        let Some(changes) = self.set.get_mut(&tick).map(std::mem::take) else {
            return;
        };
        for change in &changes {
            change(self);
        }
        self.set.insert(tick, changes);
        self.changed = true;
    }
    /// Keep the memory of a copy that nobody else holds.
    fn take_back(&mut self, mut routes: Arc<Routes>) {
        if let Some(slots) = Arc::get_mut(&mut routes) {
            slots.values_mut().for_each(|slot| slot.empty());
            self.spare.push(routes);
        }
    }
    fn is_present(&self, state: &Simulation) -> bool {
        state.tick_number() >= self.front
    }

    fn sample(&mut self, state: &Simulation, inputs: &mut TickInputs) {
        let tick = state.tick_number();
        let again = tick < self.front;
        if let Some(from) = self.again_from {
            if tick > from {
                self.set_again(tick);
            }
            if !again {
                self.again_from = None;
            }
        }
        self.keep(tick);
        self.front = self.front.max(tick + 1);

        let world = state.local_world_id();
        let changed = self.world.replace(world) != Some(world);
        let mut touched = false;
        self.routes.retain(|&(actor, _), slot| {
            if !slot.reconcile(actor, state, changed) {
                touched = true;
                return false;
            }
            slot.sample(actor, state, inputs, again);
            touched |= slot.take_touched();
            true
        });
        self.changed |= touched;
    }
    /// Keep the slots as they are at the start of `tick`.
    fn keep(&mut self, tick: u64) {
        while self.past.back().is_some_and(|(t, _)| *t >= tick) {
            let (_, routes) = self.past.pop_back().expect("just seen");
            self.take_back(routes);
        }
        let mut touched = false;
        for slot in self.routes.values_mut() {
            touched |= slot.take_touched();
        }
        let routes = match self.past.back() {
            Some((_, last)) if !self.changed && !touched => last.clone(),
            _ => {
                let mut copy = self.spare.pop().unwrap_or_default();
                let slots = Arc::get_mut(&mut copy).expect("held by nobody else");
                copy_routes_into(&self.routes, slots);
                copy
            }
        };
        self.changed = false;
        self.past.push_back((tick, routes));
        while self.past.len() > ROLLBACK_TICKS as usize {
            let (_, routes) = self.past.pop_front().expect("length checked");
            self.take_back(routes);
        }
        let oldest = self.past.front().map_or(tick, |(t, _)| *t);
        while self.set.first_key_value().is_some_and(|(&t, _)| t < oldest) {
            self.set.pop_first();
        }
    }
    fn finish(&mut self, tick: u64, state: &Simulation) {
        let mut touched = false;
        self.routes.retain(|&(actor, _), slot| {
            let alive = slot.finish(actor, tick, state);
            touched |= !alive || slot.take_touched();
            alive
        });
        self.changed |= touched;
    }

    /// Publish local samples once per actual tick, including catch-up ticks.
    /// `observe` also sees the ticks run again after a late input.
    pub fn advance(
        &mut self,
        game: &mut Game,
        elapsed: std::time::Duration,
        mut publish: impl FnMut(),
        mut observe: impl FnMut(u64, &Simulation),
    ) -> Result<(), SimError> {
        self.prepare(game)?;
        // Game calls the two hooks sequentially for each step.
        let routes = RefCell::new(&mut *self);
        game.advance_with_input(
            elapsed,
            |state, inputs| {
                // Devices are read for a new tick only.
                if routes.borrow().is_present(state) {
                    publish();
                }
                routes.borrow_mut().sample(state, inputs);
            },
            |id, state| {
                routes.borrow_mut().finish(id, state);
                observe(id, state);
            },
        )?;
        self.conclude();
        Ok(())
    }
    pub fn step(&mut self, game: &mut Game) -> Result<(), SimError> {
        self.step_observed(game, |_, _| {})
    }
    /// As `step`; `observe` sees the completed tick, and before it the
    /// ticks run again after a late input.
    pub fn step_observed(
        &mut self,
        game: &mut Game,
        mut observe: impl FnMut(u64, &Simulation),
    ) -> Result<(), SimError> {
        self.prepare(game)?;
        let routes = RefCell::new(&mut *self);
        game.step_observed(
            |state, inputs| routes.borrow_mut().sample(state, inputs),
            |id, state| {
                routes.borrow_mut().finish(id, state);
                observe(id, state);
            },
        )?;
        self.conclude();
        Ok(())
    }
}
