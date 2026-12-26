//! A world of owned entities, border copies and a schedule: one server's
//! share of the game, advanced one tick at a time.

use super::command::Commands;
use super::history::{ArchetypeFrame, Frame};
use super::key_index::{KeyIndex, KeyedWorld};
use super::snapshot::Snapshot;
use super::stage_runner::{
    apply_swaps, plan_tiles, prepare_world_system, run_tiles, PageCopy, StageShared, WorkItem,
};
use super::state_hash::world_hash;
use super::system::SystemCode;
use super::{EntityBatch, EntityRecord, Key, Schedule, SimError, TickInfo, TickInputs};
use crate::ecs::query::{Limits, ViewSource};
use crate::ecs::storage::ComponentColumn;
use crate::ecs::{
    raw_codec, ArchetypeId, ArchetypeLayout, ColumnError, Component, ComponentId, Entity,
    EntityBuilder, PageBudget, World, WorldError,
};
use crate::{game::Axis, Position, Velocity};
use latch_env::memory::Memory;
use rayon::prelude::*;
use std::sync::{Arc, Mutex};

impl Axis {
    fn project(self, world: &mut World) {
        for id in [Position::id(), Velocity::id()] {
            world.for_each(&[id], |storage| {
                let col = storage.column_mut(id).expect("matched column");
                for page in 0..col.page_count() {
                    let rows = col.page_range(page);
                    if !rows.is_empty() {
                        self.clear(col, rows);
                    }
                }
            });
        }
    }

    fn clear(self, col: &mut crate::ecs::storage::ComponentColumn, rows: std::ops::Range<usize>) {
        if col.plan().component_id == Position::id() {
            for p in col.current_mut::<Position>(rows).expect("matched position") {
                match self {
                    Self::X => p.x = 0,
                    Self::Y => p.y = 0,
                    Self::Z => p.z = 0,
                }
            }
        } else {
            for v in col.current_mut::<Velocity>(rows).expect("matched velocity") {
                match self {
                    Self::X => v.x = 0,
                    Self::Y => v.y = 0,
                    Self::Z => v.z = 0,
                }
            }
        }
    }
}

/// One server's simulation.
///
/// * `tick(inputs)` computes the next state from the current state and the
///   inputs, nothing else. Any thread count gives the same bits.
/// * Systems run over the entities this simulation owns. Border copies
///   (`set_ghosts`) can be looked up by key but never written.
/// * Between ticks, the network layer may hand entities over (`take` on one
///   server, `insert` on the other), replace the border copies, and save
///   or restore the state.
pub struct Simulation {
    world: World,
    keys: KeyIndex,
    ghosts: World,
    ghost_keys: KeyIndex,
    schedule: Schedule,
    tick: u64,
    instance: u64,
    restores: u64,
    restored_slots: usize,
    plane: Option<Axis>,
    seed: u64,
    tile_bytes: usize,
    commands: Mutex<Commands>,
    pending: Mutex<Vec<crate::events::Occurred>>,
    events: Vec<crate::events::Occurred>,
    swaps: Vec<(ArchetypeId, ComponentId)>,
    // Memory for the next stage.
    copies: Vec<PageCopy>,
    items: Vec<WorkItem>,
    moved: Moved,
}

/// Memory for `show`: who left a row, until they are in another one, and who
/// is in which row now.
type Moved = (Vec<(Key, Option<Entity>)>, Vec<(Key, ArchetypeId, usize)>);

impl Simulation {
    pub fn new(schedule: Schedule, seed: u64) -> Self {
        Self::with_page_budget(schedule, seed, PageBudget::detect())
    }

    pub fn with_page_budget(schedule: Schedule, seed: u64, budget: PageBudget) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);
        Self {
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            restored_slots: 0,
            world: World::with_page_budget(budget),
            keys: KeyIndex::default(),
            ghosts: World::with_page_budget(budget),
            ghost_keys: KeyIndex::default(),
            schedule,
            tick: 0,
            restores: 0,
            plane: None,
            seed,
            // A tile's working set: about one L1 data cache.
            tile_bytes: Memory::detect().l1.max(16 * 1024),
            commands: Default::default(),
            pending: Default::default(),
            events: Vec::new(),
            swaps: Vec::new(),
            copies: Vec::new(),
            items: Vec::new(),
            moved: Default::default(),
        }
    }

    /// Like the schedule this constraint is a rule, retained across restores.
    pub fn lock_axis(&mut self, axis: Axis) {
        self.plane = Some(axis);
        axis.project(&mut self.world);
        axis.project(&mut self.ghosts);
    }

    fn project_spawn(&mut self, entity: crate::ecs::Entity) -> Result<(), SimError> {
        if let Some(axis) = self.plane {
            let loc = self.world.locate(entity)?;
            let storage = self.world.storage_mut(loc.archetype).unwrap();
            for id in [Position::id(), Velocity::id()] {
                if let Ok(col) = storage.column_mut(id) {
                    axis.clear(col, loc.index..loc.index + 1);
                }
            }
        }
        Ok(())
    }

    /// Does a locked axis rewrite positions and velocities on restore?
    pub(crate) fn axis_locked(&self) -> bool {
        self.plane.is_some()
    }

    /// Number of the next tick to compute.
    pub fn tick_number(&self) -> u64 {
        self.tick
    }

    /// Local history invalidation, excluded from snapshots and state hashes.
    pub fn restore_count(&self) -> u64 {
        self.restores
    }

    /// Host-only identity of the current handle space. Two simulations can
    /// have the same restore count. Never save, hash or use this in game rules.
    pub fn local_world_id(&self) -> (u64, u64) {
        (self.instance, self.restore_count())
    }

    /// Is this local handle still one of the rows loaded by the last restore?
    /// A restore builds a fresh dense world at generation zero. Later spawns
    /// either append or reuse a slot with a higher generation.
    pub fn was_restored(&self, entity: crate::ecs::Entity) -> bool {
        entity.generation() == 0 && (entity.index() as usize) < self.restored_slots
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }

    /// The owned entities (read only; change them through ticks).
    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn entity_count(&self) -> usize {
        self.keys.len()
    }

    pub fn contains(&self, key: Key) -> bool {
        self.keys.contains_key(&key)
    }

    /// Local identity including generation, for detecting replacement between
    /// presentation samples. Never use this handle in a replay or state hash.
    pub fn local_entity(&self, key: Key) -> Option<crate::ecs::Entity> {
        self.keys.get(&key).copied()
    }

    /// Current value of `T` on the owned entity `key`.
    pub fn get<T: Component + Copy>(&self, key: Key) -> Option<T> {
        self.owned().get::<T>(key).ok().flatten().copied()
    }

    /// Keys of all owned entities, sorted.
    pub fn keys(&self) -> Vec<Key> {
        let mut keys: Vec<Key> = self.keys.keys().copied().collect();
        keys.sort_unstable();
        keys
    }

    /// Add an owned entity (between ticks). A body wider than the
    /// [limits](Self::limits) is refused.
    pub fn spawn(&mut self, key: Key, builder: EntityBuilder) -> Result<(), SimError> {
        super::chunk::check_width(&self.schedule.views, key, &builder)?;
        self.spawn_parts(key, builder.with(key).components())
    }

    /// As `spawn`, from the entity's components, its key among them, in
    /// ascending order. Their values were checked.
    pub(crate) fn spawn_parts<'a>(
        &mut self,
        key: Key,
        parts: impl Iterator<Item = (ComponentId, &'a [u8])> + Clone,
    ) -> Result<(), SimError> {
        if self.keys.contains_key(&key) {
            return Err(SimError::DuplicateKey { key });
        }
        let entity = self.world.spawn_parts(parts)?;
        self.project_spawn(entity)?;
        self.keys.insert(key, entity);
        Ok(())
    }

    /// Remove an owned entity now (between ticks).
    pub fn despawn(&mut self, key: Key) -> Result<(), SimError> {
        let entity = self.keys.remove(&key).ok_or(SimError::UnknownKey { key })?;
        self.world.despawn(entity)?;
        self.world.flush_despawns()?;
        Ok(())
    }

    /// Compute one tick: set the inputs, run every stage, apply spawns and
    /// despawns, advance the tick number.
    pub fn tick(&mut self, inputs: &TickInputs) -> Result<(), SimError> {
        self.events.clear();
        self.pending.get_mut().unwrap().clear();
        // Those of a tick that failed.
        self.commands
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.apply_inputs(inputs)?;
        if let Some(axis) = self.plane {
            if !inputs.is_empty() {
                axis.project(&mut self.world);
                axis.project(&mut self.ghosts);
            }
        }
        let info = TickInfo {
            tick: self.tick,
            seed: self.seed,
        };
        let limits = self.limits();
        self.schedule
            .views
            .build(&ViewSource::with_copies(&self.world, &self.ghosts, limits))?;
        for stage in 0..self.schedule.stages.len() {
            self.run_stage(stage, &info)?;
            if let Some(axis) = self.plane {
                axis.project(&mut self.world);
            }
        }
        self.apply_commands()?;
        let mut events = std::mem::take(self.pending.get_mut().unwrap());
        crate::events::finish(&mut events, self);
        let mut next = std::mem::replace(&mut self.events, events);
        // The two lists take turns: both get room for the most events.
        next.clear();
        next.reserve(self.events.capacity());
        *self.pending.get_mut().unwrap() = next;
        self.tick += 1;
        Ok(())
    }

    /// Events of the most recent completed tick, in deterministic order.
    /// Cleared on restore. Copy any needed values before the next tick.
    pub fn events(&self) -> &[crate::events::Occurred] {
        &self.events
    }

    /// So many events fit without asking for memory.
    pub(super) fn events_room(&self) -> usize {
        self.events.capacity()
    }

    /// Hash of every owned entity's state, independent of storage order;
    /// the hashes of disjoint simulations add up (wrapping) to the hash of
    /// one simulation holding all their entities.
    pub fn state_hash(&self) -> u64 {
        world_hash(&self.world)
    }

    pub fn save(&self) -> Snapshot {
        Snapshot::capture(&self.world, self.tick, self.seed)
    }

    /// Replace the owned state by `snapshot` (border copies are cleared:
    /// send them again for the snapshot's tick).
    ///
    /// The snapshot is checked against the registered component layouts
    /// first (see [`Snapshot::validate`]); a mismatch is refused and the
    /// simulation is left as it was.
    pub fn restore(&mut self, snapshot: &Snapshot) -> Result<(), SimError> {
        snapshot.validate()?;
        self.restore_columns(
            snapshot.tick,
            snapshot.seed,
            snapshot.archetypes.iter().map(|image| {
                let columns = image.columns.iter().map(Vec::as_slice);
                (&image.layout, image.rows, columns)
            }),
        )
    }

    /// Fill the world anew from whole columns: per archetype its layout, row
    /// count and one byte run per component in layout order. The world's
    /// memory is used again. Columns that do not fit are refused before
    /// anything changes.
    pub(crate) fn restore_columns<'a, C>(
        &mut self,
        tick: u64,
        seed: u64,
        archetypes: impl Iterator<Item = (&'a ArchetypeLayout, usize, C)> + Clone,
    ) -> Result<(), SimError>
    where
        C: Iterator<Item = &'a [u8]> + Clone,
    {
        for (layout, rows, columns) in archetypes.clone() {
            check_columns(layout, rows, columns)?;
        }
        self.world.clear();
        self.keys.clear();
        for (layout, rows, columns) in archetypes.filter(|&(_, rows, _)| rows > 0) {
            // A key twice in one state: the last one counts.
            append_keyed(&mut self.world, &mut self.keys, layout, rows, columns)?;
        }
        if let Some(axis) = self.plane {
            axis.project(&mut self.world);
        }
        self.events.clear();
        self.restored_slots = self.world.allocated_slots();
        self.ghosts.clear();
        self.ghost_keys.clear();
        self.restores = self.restores.wrapping_add(1);
        self.tick = tick;
        self.seed = seed;
        Ok(())
    }

    /// Become a copy of `frame`, in place: entities that stay keep their
    /// local handles, and only columns that differ from `shown` (the frame
    /// this simulation is a copy of now) are written. Not a restore: the
    /// handle space stays the same. Only the current buffers are written,
    /// so a simulation used like this must never tick (see `View`).
    pub(super) fn show(
        &mut self,
        frame: &Frame,
        shown: Option<&Frame>,
    ) -> Result<(), SimError> {
        // Nothing changes before every column is known to fit.
        for archetype in &frame.archetypes {
            archetype.check()?;
        }
        let empty: &[ArchetypeFrame] = &[];
        let old = shown.map_or(empty, |f| &f.archetypes);
        let before = |id| old.iter().find(|a| a.id == id);

        // Who left a row, and who is in one now.
        let (mut left, mut placed) = std::mem::take(&mut self.moved);
        left.clear();
        placed.clear();
        // At most every entity moves, whether it did before or not.
        left.reserve(self.keys.len());
        placed.reserve(frame.archetypes.iter().map(|a| a.rows).sum());
        let gone = old
            .iter()
            .filter(|a| !frame.archetypes.iter().any(|b| b.id == a.id))
            .map(|a| (Some(a), None));
        let here = frame.archetypes.iter().map(|b| (before(b.id), Some(b)));
        for (was, is) in gone.chain(here) {
            let (old_keys, new_keys) = (was.and_then(|a| a.keys()), is.and_then(|b| b.keys()));
            if let (Some(a), Some(b)) = (old_keys, new_keys) {
                if std::ptr::eq(a, b) {
                    continue;
                }
            }
            let Some(either) = is.or(was) else { continue };
            let (a, b) = (old_keys.unwrap_or(&[]), new_keys.unwrap_or(&[]));
            for row in 0..a.len().max(b.len()) {
                let (old_key, new_key) = (a.get(row), b.get(row));
                if old_key == new_key {
                    continue;
                }
                if let Some(raw) = old_key {
                    let key = Key(u64::from_le_bytes(*raw));
                    if let Some(entity) = self.keys.remove(&key) {
                        left.push((key, Some(entity)));
                    }
                }
                if let Some(raw) = new_key {
                    placed.push((Key(u64::from_le_bytes(*raw)), either.id, row));
                }
            }
            self.world.resize_archetype(either.layout(), b.len())?;
        }
        left.sort_unstable_by_key(|&(key, _)| key);
        for &(key, archetype, row) in &placed {
            let known = left.binary_search_by_key(&key, |&(key, _)| key).ok();
            let entity = known.and_then(|at| left[at].1.take());
            let entity = self.world.assign_row(entity, archetype, row)?;
            self.keys.insert(key, entity);
        }
        for entity in left.iter().filter_map(|&(_, entity)| entity) {
            self.world.forget(entity)?;
        }
        self.moved = (left, placed);

        for archetype in &frame.archetypes {
            let was = before(archetype.id);
            let components = archetype.layout().components();
            for (index, (&component, image)) in
                components.iter().zip(&archetype.columns).enumerate()
            {
                let same = was
                    .and_then(|a| a.columns.get(index))
                    .is_some_and(|old| Arc::ptr_eq(&old.bytes, &image.bytes));
                if !same {
                    let storage = self
                        .world
                        .storage_mut(archetype.id)
                        .expect("made when its first row came");
                    storage.column_mut(component)?.overwrite_cur(&image.bytes)?;
                }
            }
        }
        self.tick = frame.tick;
        self.seed = frame.seed;
        self.events.clone_from(&frame.events);
        Ok(())
    }

    /// Copy of the owned entity `key`, to send as a border copy.
    pub fn record(&self, key: Key) -> Option<EntityRecord> {
        let entity = *self.keys.get(&key)?;
        let loc = self.world.locate(entity).ok()?;
        let storage = self.world.storage(loc.archetype)?;
        let mut components = Vec::with_capacity(storage.columns().len());
        for column in storage.columns() {
            let id = column.plan().component_id;
            if id == Key::id() {
                continue;
            }
            let bytes = column.slice_read(loc.index..loc.index + 1).ok()?;
            components.push((id, bytes.to_vec()));
        }
        Some(EntityRecord { key, components })
    }

    /// Hand the owned entity `key` over: remove it and return its record
    /// for the new owner's `insert`.
    pub fn take(&mut self, key: Key) -> Result<EntityRecord, SimError> {
        let record = self.record(key).ok_or(SimError::UnknownKey { key })?;
        self.despawn(key)?;
        Ok(record)
    }

    /// Take over an entity another server handed over.
    pub fn insert(&mut self, record: &EntityRecord) -> Result<(), SimError> {
        if self.keys.contains_key(&record.key) {
            return Err(SimError::DuplicateKey { key: record.key });
        }
        let entity = spawn_record(&mut self.world, record)?;
        self.project_spawn(entity)?;
        self.keys.insert(record.key, entity);
        Ok(())
    }

    /// Replace all border copies: entities other servers own that this
    /// one's systems may look up, as of the start of the next tick. After
    /// an error there are the ones from before, or none.
    pub fn set_ghosts(&mut self, records: &[EntityRecord]) -> Result<(), SimError> {
        self.check_not_owned(records.iter().map(|record| record.key))?;
        self.refill_ghosts(|ghosts, keys| {
            for record in records {
                if keys.contains_key(&record.key) {
                    return Err(SimError::DuplicateKey { key: record.key });
                }
                keys.insert(record.key, spawn_record(ghosts, record)?);
            }
            Ok(())
        })
    }

    /// How far the systems look and how wide the bodies are, as
    /// [`Schedule::with_limits`] said. `None` if it said nothing and no
    /// system queries a view. Border copies must reach as far as
    /// [`Limits::margin`].
    pub fn limits(&self) -> Option<Limits> {
        self.schedule.views.limits()
    }

    /// Copies of the owned entities in these rows: per archetype its rows,
    /// ascending. As `record`, for many at once. They replace what `batch`
    /// held, in its memory.
    pub fn gather(
        &self,
        rows: &[(ArchetypeId, Vec<usize>)],
        batch: &mut EntityBatch,
    ) -> Result<(), SimError> {
        batch.clear();
        for (archetype, rows) in rows.iter().filter(|(_, rows)| !rows.is_empty()) {
            let storage =
                self.world
                    .storage(*archetype)
                    .ok_or(crate::ecs::WorldError::MissingArchetype {
                        archetype_id: *archetype,
                    })?;
            let columns = storage.columns();
            let table = batch.add_table(&storage.plan().layout, rows.len());
            // The rows lie apart, so this waits for memory: worth sharing out.
            if rows.len() >= 4096 {
                let pairs = columns.par_iter().zip(&mut table.columns);
                pairs.try_for_each(|(from, to)| copy_rows(from, rows, to))?;
            } else {
                for (from, to) in columns.iter().zip(&mut table.columns) {
                    copy_rows(from, rows, to)?;
                }
            }
        }
        Ok(())
    }

    /// Hand these owned entities over: remove them all at once, after
    /// `gather` copied them for their new owners. The rows of the entities
    /// that stay may change.
    pub fn release(&mut self, batch: &EntityBatch) -> Result<(), SimError> {
        for key in batch.keys() {
            let entity = self.keys.remove(&key).ok_or(SimError::UnknownKey { key })?;
            self.world.despawn(entity)?;
        }
        self.world.flush_despawns()?;
        Ok(())
    }

    /// Take over the entities another server handed over.
    pub fn insert_batch(&mut self, batch: &EntityBatch) -> Result<(), SimError> {
        if let Some(key) = batch.keys().find(|key| self.keys.contains_key(key)) {
            return Err(SimError::DuplicateKey { key });
        }
        spawn_batch(&mut self.world, &mut self.keys, batch)?;
        if self.plane.is_some() {
            for key in batch.keys() {
                self.project_spawn(self.keys[&key])?;
            }
        }
        Ok(())
    }

    /// As `set_ghosts`, from one batch per server that sent copies.
    /// The memory of the copies there were is used again.
    pub fn set_ghost_batches<'a>(
        &mut self,
        batches: impl Iterator<Item = &'a EntityBatch> + Clone,
    ) -> Result<(), SimError> {
        self.check_not_owned(batches.clone().flat_map(EntityBatch::keys))?;
        self.refill_ghosts(|ghosts, keys| {
            for batch in batches {
                spawn_batch(ghosts, keys, batch)?;
            }
            Ok(())
        })
    }

    fn check_not_owned(&self, mut keys: impl Iterator<Item = Key>) -> Result<(), SimError> {
        match keys.find(|key| self.keys.contains_key(key)) {
            Some(key) => Err(SimError::GhostIsOwned { key }),
            None => Ok(()),
        }
    }

    fn refill_ghosts(
        &mut self,
        fill: impl FnOnce(&mut World, &mut KeyIndex) -> Result<(), SimError>,
    ) -> Result<(), SimError> {
        self.ghosts.clear();
        self.ghost_keys.clear();
        let filled = fill(&mut self.ghosts, &mut self.ghost_keys);
        if filled.is_err() {
            self.ghosts.clear();
            self.ghost_keys.clear();
        }
        if let Some(axis) = self.plane {
            axis.project(&mut self.ghosts);
        }
        filled
    }

    /// Keys of all border copies, sorted.
    pub fn ghost_keys(&self) -> Vec<Key> {
        let mut keys: Vec<Key> = self.ghost_keys.keys().copied().collect();
        keys.sort_unstable();
        keys
    }

    pub fn ghost_count(&self) -> usize {
        self.ghost_keys.len()
    }

    fn owned(&self) -> KeyedWorld<'_> {
        KeyedWorld {
            world: &self.world,
            keys: &self.keys,
        }
    }

    /// Inputs also go to border copies: what another server's systems see on
    /// an entity this tick, this server's systems must see on its copy.
    fn apply_inputs(&mut self, inputs: &TickInputs) -> Result<(), SimError> {
        for (key, component, bytes) in inputs.iter() {
            let (world, entity) = if let Some(&entity) = self.keys.get(&key) {
                (&mut self.world, entity)
            } else if let Some(&entity) = self.ghost_keys.get(&key) {
                (&mut self.ghosts, entity)
            } else {
                continue; // another server owns it, too far away to matter here
            };
            let loc = world.locate(entity)?;
            let storage = world
                .storage_mut(loc.archetype)
                .ok_or(SimError::UnknownKey { key })?;
            let column = storage
                .column_mut(component)
                .map_err(|_| SimError::InputComponentMissing { key, component })?;
            column.write_cur_at(loc.index, bytes)?;
        }
        Ok(())
    }

    fn run_stage(&mut self, stage: usize, info: &TickInfo) -> Result<(), SimError> {
        let Self {
            world,
            keys,
            ghosts,
            ghost_keys,
            schedule,
            tile_bytes,
            commands,
            pending,
            swaps,
            copies,
            items,
            ..
        } = self;
        let stage = &schedule.stages[stage];

        for &index in &stage.world_systems {
            let system = &mut schedule.systems[index];
            prepare_world_system(world, system, swaps, copies);
            if let SystemCode::World(f) = &mut system.code {
                let mut output = super::WorldOutput {
                    info,
                    system: index,
                    name: &system.name,
                    queries: &system.queries,
                    views: &schedule.views,
                    streams: &system.streams,
                    commands: commands.get_mut().unwrap(),
                    events: pending.get_mut().unwrap(),
                };
                f(world, ghosts, info, &mut output).map_err(|source| SimError::System {
                    name: system.name.clone(),
                    source,
                })?;
            }
        }

        if !stage.row_systems.is_empty() {
            let systems = &schedule.systems;
            plan_tiles(world, systems, stage, *tile_bytes, swaps, items);
            let shared = StageShared {
                systems: &schedule.systems,
                info,
                owned: KeyedWorld { world, keys },
                ghosts: KeyedWorld {
                    world: ghosts,
                    keys: ghost_keys,
                },
                views: &schedule.views,
                commands,
                events: pending,
            };
            run_tiles(&shared, items)?;
        }

        apply_swaps(world, swaps);
        Ok(())
    }

    /// Despawns, then spawns, each in key order.
    fn apply_commands(&mut self) -> Result<(), SimError> {
        let list = self.commands.get_mut().unwrap_or_else(|e| e.into_inner());
        let mut commands = std::mem::take(list);
        commands.sort();
        let mut despawned = false;
        for key in &commands.despawns {
            if let Some(entity) = self.keys.remove(key) {
                self.world.despawn(entity)?;
                despawned = true;
            }
        }
        if despawned {
            self.world.flush_despawns()?;
        }
        for (key, parts) in commands.spawns.iter(0..commands.spawns.len()) {
            self.spawn_parts(key, parts)?;
        }
        // Give the (empty) lists back to keep their memory.
        commands.clear();
        *self.commands.get_mut().unwrap_or_else(|e| e.into_inner()) = commands;
        Ok(())
    }
}

/// The current values in these rows, ascending, one after another.
fn copy_rows(
    column: &ComponentColumn,
    rows: &[usize],
    to: &mut Vec<u8>,
) -> Result<(), ColumnError> {
    let (stride, per_page) = (column.stride(), column.rows_per_page());
    // Not through `to`: the lists of the columns lie side by side, and
    // threads that each write their length wait for one another.
    let mut bytes = std::mem::take(to);
    bytes.clear();
    bytes.reserve(rows.len() * stride);
    let (mut page, mut run): (usize, &[u8]) = (usize::MAX, &[]);
    for &row in rows {
        if row / per_page != page {
            page = row / per_page;
            run = column.slice_read(column.page_range(page))?;
        }
        let at = row % per_page * stride;
        bytes.extend_from_slice(&run[at..at + stride]);
    }
    *to = bytes;
    Ok(())
}

fn spawn_batch(
    world: &mut World,
    keys: &mut KeyIndex,
    batch: &EntityBatch,
) -> Result<(), SimError> {
    keys.reserve(batch.len());
    for table in &batch.tables {
        let columns = table.columns.iter().map(Vec::as_slice);
        check_columns(&table.layout, table.rows, columns.clone())?;
        let twice = append_keyed(world, keys, &table.layout, table.rows, columns)?;
        if let Some(key) = twice {
            return Err(SimError::DuplicateKey { key });
        }
    }
    Ok(())
}

/// One whole value per row and component, in layout order?
fn check_columns<'a>(
    layout: &ArchetypeLayout,
    rows: usize,
    columns: impl Iterator<Item = &'a [u8]> + Clone,
) -> Result<(), SimError> {
    let (expected, got) = (layout.components().len(), columns.clone().count());
    if expected != got {
        return Err(WorldError::ComponentCountMismatch { expected, got }.into());
    }
    for (&component, bytes) in layout.components().iter().zip(columns) {
        raw_codec(component)?.check_column(rows, bytes)?;
    }
    Ok(())
}

/// Append checked columns to `world` and their keys to `keys`. Returns a key
/// that was there already, if any.
fn append_keyed<'a>(
    world: &mut World,
    keys: &mut KeyIndex,
    layout: &ArchetypeLayout,
    rows: usize,
    columns: impl Iterator<Item = &'a [u8]> + Clone,
) -> Result<Option<Key>, SimError> {
    let key_column = layout.components().iter().position(|&c| c == Key::id());
    let raw = key_column.and_then(|k| columns.clone().nth(k));
    let mut raw = raw.unwrap_or(&[]).as_chunks::<8>().0.iter();
    let mut twice = None;
    world.append_rows(layout, rows, columns, |entity| {
        if let Some(bytes) = raw.next() {
            let key = Key(u64::from_le_bytes(*bytes));
            if keys.insert(key, entity).is_some() {
                twice = Some(key);
            }
        }
    })?;
    Ok(twice)
}

fn spawn_record(world: &mut World, record: &EntityRecord) -> Result<Entity, SimError> {
    let mut entity = EntityBuilder::new().with(record.key);
    let values = record.components.iter();
    let values = values.map(|(id, bytes)| (*id, bytes.as_slice()));
    let key = record.key.0.to_le_bytes();
    // Before the world changes.
    crate::ecs::check_values(values.clone().chain([(Key::id(), &key[..])])).map_err(WorldError::from)?;
    values.for_each(|(id, bytes)| entity.put(id, bytes));
    Ok(world.spawn_parts(entity.components())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::System;

    /// Threads record spawns in any order, so that order must not count.
    #[test]
    fn new_entities_are_in_key_order_not_in_the_order_they_were_asked_for() {
        let spawn = System::new("spawn").reads::<Position>().each(|c| {
            for n in 0..100 {
                c.spawn(Key::derive(Key(1), 0, n), EntityBuilder::new())?;
            }
            Ok(())
        });
        let mut sim = Simulation::new(Schedule::build(vec![spawn]).unwrap(), 1);
        let at = EntityBuilder::new().with(Position { x: 1, y: 2, z: 3 });
        sim.spawn(Key(1), at).unwrap();
        sim.tick(&TickInputs::new()).unwrap();
        let new = ArchetypeLayout::new(vec![Key::id()]).id();
        let column = sim.world().storage(new).unwrap().column(Key::id());
        let keys = column.unwrap().slice_read_typed::<Key>(0..100).unwrap();
        assert!(keys.is_sorted_by(|a, b| a < b));
    }

    /// The lists for events take turns: the one that did not see the busiest
    /// tick must be ready for another one.
    #[test]
    fn both_event_lists_have_room_for_the_busiest_tick() {
        #[derive(Clone, Copy)]
        struct Bang;
        impl crate::events::Event for Bang {
            const KIND: &'static str = "simulation.Bang";
        }
        let bang = System::new("bang").reads::<Position>().each(|c| {
            let count = if c.info().tick == 0 { 1_000 } else { 0 };
            (0..count).try_for_each(|_| c.emit(0, Bang))
        });
        let mut sim = Simulation::new(Schedule::build(vec![bang]).unwrap(), 1);
        let at = EntityBuilder::new().with(Position { x: 1, y: 2, z: 3 });
        sim.spawn(Key(1), at).unwrap();
        for _ in 0..3 {
            sim.tick(&TickInputs::new()).unwrap();
            assert!(sim.events.capacity() >= 1_000);
            assert!(sim.pending.get_mut().unwrap().capacity() >= 1_000);
        }
    }

    #[test]
    fn a_failed_tick_leaves_no_spawns_for_the_next_one() {
        let spawn = System::new("spawn").writes::<Position>().each(|c| {
            c.despawn(0)?;
            c.spawn(Key(9), EntityBuilder::new())
        });
        let mut failed = false;
        let fail = System::new("fail").reads::<Position>();
        let fail = fail.run_world(move |_, _| {
            if std::mem::replace(&mut failed, true) {
                return Ok(());
            }
            Err("the first time".into())
        });
        let mut sim = Simulation::new(Schedule::build(vec![spawn, fail]).unwrap(), 1);
        let at = EntityBuilder::new().with(Position { x: 1, y: 2, z: 3 });
        sim.spawn(Key(1), at).unwrap();
        let start = sim.save();
        assert!(sim.tick(&TickInputs::new()).is_err());
        sim.restore(&start).unwrap();
        sim.tick(&TickInputs::new()).unwrap();
        assert_eq!(sim.keys(), vec![Key(9)]);
    }

    #[test]
    fn columns_that_do_not_fit_are_refused_before_anything_changes() {
        let mut sim = Simulation::new(Schedule::build(Vec::new()).unwrap(), 1);
        let at = EntityBuilder::new().with(Position { x: 1, y: 2, z: 3 });
        sim.spawn(Key(1), at).unwrap();
        let hash = sim.state_hash();
        let good = ArchetypeLayout::new(vec![Key::id()]);
        let bad = ArchetypeLayout::new(vec![Key::id(), Position::id()]);
        let (key, short) = (7u64.to_le_bytes(), [0; 5]);
        let mut columns = [&key[..], &short[..]];
        if bad.components()[0] != Key::id() {
            columns.reverse();
        }
        for count in [2, 1] {
            let images = [(&good, vec![&key[..]]), (&bad, columns[..count].to_vec())];
            let images = images.iter().map(|(l, c)| (*l, 1, c.iter().copied()));
            assert!(sim.restore_columns(9, 9, images).is_err());
            assert_eq!((sim.state_hash(), sim.keys()), (hash, vec![Key(1)]));
        }
    }
}
