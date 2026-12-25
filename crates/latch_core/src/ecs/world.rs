use crate::ecs::{
    storage::{plan_archetype, ArchetypeStorage, PageBudget, PlanError, StorageError},
    ArchetypeId, ArchetypeLayout, ComponentId, Entity, EntityBuilder, EntityBuilderError, EntityId,
    EntityLoc, Generation, LayoutError, SystemDescriptor, SystemHandle, SystemRegistrationError,
    SystemRegistry,
};
use std::{
    collections::{BTreeMap, HashMap},
    convert::TryFrom,
};
use thiserror::Error;

struct ArchetypeEntry {
    storage: ArchetypeStorage,
    pending_despawns: Vec<usize>,
}

impl ArchetypeEntry {
    fn new(storage: ArchetypeStorage) -> Self {
        Self {
            storage,
            pending_despawns: Vec::new(),
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct SlotLocation {
    archetype: ArchetypeId,
    row: usize,
}

#[derive(Debug)]
struct EntitySlot {
    generation: Generation,
    location: Option<SlotLocation>,
}

impl EntitySlot {
    fn new() -> Self {
        Self {
            generation: 0,
            location: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum WorldError {
    #[error(transparent)]
    Builder(#[from] EntityBuilderError),
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("entity {entity:?} refers to unknown index")]
    UnknownEntity { entity: Entity },
    #[error("entity {entity:?} is stale")]
    StaleEntity { entity: Entity },
    #[error("entity {entity:?} is not alive")]
    EntityNotAlive { entity: Entity },
    #[error("entity index overflow: {index}")]
    EntityIndexOverflow { index: usize },
    #[error("entity slot missing for id {entity_id}")]
    UnknownEntityIndex { entity_id: EntityId },
    #[error("expected {expected} component byte slices, got {got}")]
    ComponentCountMismatch { expected: usize, got: usize },
    #[error("storage for archetype {archetype_id} missing")]
    MissingArchetype { archetype_id: ArchetypeId },
}

pub struct World {
    page_budget: PageBudget,
    /// Ordered by `ArchetypeId`: every walk over archetypes (`for_each`,
    /// despawn flush) has the same order in every process.
    storages: BTreeMap<ArchetypeId, ArchetypeEntry>,
    /// Lookup only; each list is kept in ascending `ArchetypeId` order.
    component_index: HashMap<ComponentId, Vec<ArchetypeId>>,
    systems: SystemRegistry,
    slots: Vec<EntitySlot>,
    free_list: Vec<EntityId>,
    live_count: usize,
}

impl World {
    pub fn new() -> Self {
        Self::with_page_budget(PageBudget::detect())
    }

    pub fn with_page_budget(page_budget: PageBudget) -> Self {
        Self {
            page_budget,
            storages: BTreeMap::new(),
            component_index: HashMap::new(),
            systems: SystemRegistry::new(),
            slots: Vec::new(),
            free_list: Vec::new(),
            live_count: 0,
        }
    }

    pub fn page_budget(&self) -> PageBudget {
        self.page_budget
    }

    pub fn set_page_budget(&mut self, budget: PageBudget) {
        self.page_budget = budget;
    }

    pub fn spawn(&mut self, builder: EntityBuilder) -> Result<Entity, WorldError> {
        let blueprint = builder.build()?;
        let archetype_id = blueprint.layout().id();
        self.ensure_archetype_exists(blueprint.layout())?;

        let (entity, entity_id) = self.allocate_entity()?;

        let row = {
            let entry = self
                .storages
                .get_mut(&archetype_id)
                .ok_or(WorldError::MissingArchetype { archetype_id })?;
            let row = entry.storage.alloc_row(entity_id)?;
            for component in blueprint.components() {
                entry.storage.write_component(
                    component.component_id(),
                    row,
                    component.bytes(),
                    None,
                )?;
            }
            row
        };

        self.record_location(
            entity_id,
            SlotLocation {
                archetype: archetype_id,
                row,
            },
        )?;
        self.live_count += 1;
        Ok(entity)
    }

    /// Spawn one entity of `layout` from raw component bytes, one slice per
    /// component in `layout.components()` order (for snapshots and network
    /// records; no per-entity allocation besides storage growth).
    pub fn spawn_raw(
        &mut self,
        layout: &ArchetypeLayout,
        components: &[&[u8]],
    ) -> Result<Entity, WorldError> {
        if components.len() != layout.components().len() {
            return Err(WorldError::ComponentCountMismatch {
                expected: layout.components().len(),
                got: components.len(),
            });
        }
        // Check every value before the world changes: a refused entity
        // leaves no archetype, slot or row behind.
        crate::ecs::check_values(
            layout
                .components()
                .iter()
                .copied()
                .zip(components.iter().copied()),
        )?;
        let archetype_id = layout.id();
        self.ensure_archetype_exists(layout)?;
        let (entity, entity_id) = self.allocate_entity()?;
        let row = {
            let entry = self
                .storages
                .get_mut(&archetype_id)
                .ok_or(WorldError::MissingArchetype { archetype_id })?;
            let row = entry.storage.alloc_row(entity_id)?;
            for (&component_id, bytes) in layout.components().iter().zip(components) {
                entry
                    .storage
                    .write_component(component_id, row, bytes, None)?;
            }
            row
        };
        self.record_location(
            entity_id,
            SlotLocation {
                archetype: archetype_id,
                row,
            },
        )?;
        self.live_count += 1;
        Ok(entity)
    }

    /// Spawn `rows` entities of `layout` at once from whole columns: one
    /// byte run of `rows * stride` per component, in `layout.components()`
    /// order. Rows are appended in the given order (for snapshot restores).
    pub fn spawn_raw_bulk(
        &mut self,
        layout: &ArchetypeLayout,
        rows: usize,
        columns: &[&[u8]],
    ) -> Result<Vec<Entity>, WorldError> {
        if columns.len() != layout.components().len() {
            return Err(WorldError::ComponentCountMismatch {
                expected: layout.components().len(),
                got: columns.len(),
            });
        }
        // Once per column, before any entity is allocated.
        for (&component, bytes) in layout.components().iter().zip(columns) {
            crate::ecs::raw_codec(component)?.check_column(rows, bytes)?;
        }
        if rows == 0 {
            return Ok(Vec::new());
        }
        let mut entities = Vec::with_capacity(rows);
        self.append_rows(layout, rows, columns.iter().copied(), |entity| {
            entities.push(entity)
        })?;
        Ok(entities)
    }

    /// `spawn_raw_bulk` for columns already checked, telling `spawned` of
    /// every new entity in row order.
    pub(crate) fn append_rows<'a>(
        &mut self,
        layout: &ArchetypeLayout,
        rows: usize,
        columns: impl Iterator<Item = &'a [u8]>,
        mut spawned: impl FnMut(Entity),
    ) -> Result<(), WorldError> {
        // Before anything changes: every row can get a slot.
        let index = self.slots.len() + rows;
        u32::try_from(index).map_err(|_| WorldError::EntityIndexOverflow { index })?;
        self.ensure_archetype_exists(layout)?;
        let archetype = layout.id();
        let Self {
            storages,
            slots,
            free_list,
            ..
        } = self;
        let storage = &mut storages
            .get_mut(&archetype)
            .ok_or(WorldError::MissingArchetype {
                archetype_id: archetype,
            })?
            .storage;
        let start = storage.entity_count();
        storage.alloc_bulk(rows, |row| {
            let id = free_list.pop().unwrap_or_else(|| {
                slots.push(EntitySlot::new());
                (slots.len() - 1) as EntityId
            });
            let slot = &mut slots[id as usize];
            slot.location = Some(SlotLocation { archetype, row });
            spawned(Entity::new(id, slot.generation));
            id
        });
        for (&component_id, bytes) in layout.components().iter().zip(columns) {
            storage
                .column_mut(component_id)?
                .write_rows_both(start, bytes)
                .map_err(StorageError::from)?;
        }
        self.live_count += rows;
        Ok(())
    }

    /// Remove every entity and keep the memory they were in. Handles count
    /// from the start again, as in a new world: old ones mean nothing now.
    pub(crate) fn clear(&mut self) {
        for entry in self.storages.values_mut() {
            entry.storage.clear();
            entry.pending_despawns.clear();
        }
        self.slots.clear();
        self.free_list.clear();
        self.live_count = 0;
    }

    /// Give the archetype of `layout` exactly `rows` rows, for a world that
    /// copies another one ([`View`](crate::scheduler::View)). The caller
    /// says with `assign_row` and `forget` who is in them, and writes them.
    pub(crate) fn resize_archetype(
        &mut self,
        layout: &ArchetypeLayout,
        rows: usize,
    ) -> Result<(), WorldError> {
        self.ensure_archetype_exists(layout)?;
        let archetype_id = layout.id();
        let entry = self
            .storages
            .get_mut(&archetype_id)
            .ok_or(WorldError::MissingArchetype { archetype_id })?;
        self.live_count = self.live_count + rows - entry.storage.entity_count();
        entry.storage.resize(rows)?;
        Ok(())
    }

    /// Say that `entity` (a new one for `None`) is in this row now.
    pub(crate) fn assign_row(
        &mut self,
        entity: Option<Entity>,
        archetype: ArchetypeId,
        row: usize,
    ) -> Result<Entity, WorldError> {
        let entity = match entity {
            Some(entity) => entity,
            None => self.allocate_entity()?.0,
        };
        self.storages
            .get_mut(&archetype)
            .ok_or(WorldError::MissingArchetype {
                archetype_id: archetype,
            })?
            .storage
            .set_entity_id(row, entity.index())?;
        self.record_location(entity.index(), SlotLocation { archetype, row })?;
        Ok(entity)
    }

    /// The entity is in no row any more; its handle becomes stale.
    pub(crate) fn forget(&mut self, entity: Entity) -> Result<(), WorldError> {
        let entity_id = entity.index();
        let slot = self
            .slots
            .get_mut(entity_id as usize)
            .ok_or(WorldError::UnknownEntityIndex { entity_id })?;
        slot.location = None;
        self.finish_despawn(entity_id)
    }

    pub fn despawn(&mut self, entity: Entity) -> Result<(), WorldError> {
        let index = entity.index() as usize;
        let slot = self
            .slots
            .get_mut(index)
            .ok_or(WorldError::UnknownEntity { entity })?;
        if slot.generation != entity.generation() {
            return Err(WorldError::StaleEntity { entity });
        }
        let location = slot
            .location
            .take()
            .ok_or(WorldError::EntityNotAlive { entity })?;
        let entry =
            self.storages
                .get_mut(&location.archetype)
                .ok_or(WorldError::MissingArchetype {
                    archetype_id: location.archetype,
                })?;
        entry.pending_despawns.push(location.row);
        self.live_count = self.live_count.saturating_sub(1);
        Ok(())
    }

    pub fn flush_despawns(&mut self) -> Result<(), WorldError> {
        let archetype_ids: Vec<ArchetypeId> = self
            .storages
            .iter()
            .filter(|(_, entry)| !entry.pending_despawns.is_empty())
            .map(|(id, _)| *id)
            .collect();

        for archetype_id in archetype_ids {
            let mut victims = Vec::new();
            let mut move_updates = Vec::new();
            {
                let entry = self
                    .storages
                    .get_mut(&archetype_id)
                    .ok_or(WorldError::MissingArchetype { archetype_id })?;
                if entry.pending_despawns.is_empty() {
                    continue;
                }
                entry.pending_despawns.sort_unstable();
                entry.pending_despawns.dedup();

                for &row in &entry.pending_despawns {
                    victims.push(entry.storage.entity_id_at(row)?);
                }

                let mut move_rows = Vec::new();
                entry.storage.free_bulk_swap_remove(
                    entry.pending_despawns.clone(),
                    |from, to| {
                        move_rows.push((from, to));
                    },
                )?;
                entry.pending_despawns.clear();

                for (_from, to) in move_rows {
                    let entity_id = entry.storage.entity_id_at(to)?;
                    move_updates.push((entity_id, to));
                }
            }

            for entity_id in victims {
                self.finish_despawn(entity_id)?;
            }
            for (entity_id, row) in move_updates {
                self.update_entity_location(entity_id, archetype_id, row)?;
            }
        }

        Ok(())
    }

    pub fn locate(&self, entity: Entity) -> Result<EntityLoc, WorldError> {
        let index = entity.index() as usize;
        let slot = self
            .slots
            .get(index)
            .ok_or(WorldError::UnknownEntity { entity })?;
        if slot.generation != entity.generation() {
            return Err(WorldError::StaleEntity { entity });
        }
        let location = slot.location.ok_or(WorldError::EntityNotAlive { entity })?;
        Ok(EntityLoc::new(
            location.archetype,
            location.row,
            slot.generation,
        ))
    }

    pub fn storage(&self, archetype: ArchetypeId) -> Option<&ArchetypeStorage> {
        self.storages.get(&archetype).map(|entry| &entry.storage)
    }

    pub fn storage_mut(&mut self, archetype: ArchetypeId) -> Option<&mut ArchetypeStorage> {
        self.storages
            .get_mut(&archetype)
            .map(|entry| &mut entry.storage)
    }

    /// Every archetype storage, in ascending `ArchetypeId` order.
    pub fn archetypes(&self) -> impl Iterator<Item = (ArchetypeId, &ArchetypeStorage)> {
        self.storages
            .iter()
            .map(|(id, entry)| (*id, &entry.storage))
    }

    pub fn archetypes_with(&self, component_id: ComponentId) -> &[ArchetypeId] {
        self.component_index
            .get(&component_id)
            .map(|ids| ids.as_slice())
            .unwrap_or(&[])
    }

    pub fn register_system(
        &mut self,
        descriptor: SystemDescriptor,
    ) -> Result<SystemHandle, SystemRegistrationError> {
        self.systems.register(descriptor)
    }

    pub fn system_descriptor(&self, handle: SystemHandle) -> Option<&SystemDescriptor> {
        self.systems.descriptor(handle)
    }

    pub fn system_components(&self, handle: SystemHandle) -> Option<&[ComponentId]> {
        self.systems.component_filter(handle)
    }

    pub fn system_read_components(&self, handle: SystemHandle) -> Option<&[ComponentId]> {
        self.systems.read_components(handle)
    }

    pub fn system_write_components(&self, handle: SystemHandle) -> Option<&[ComponentId]> {
        self.systems.write_components(handle)
    }

    pub fn systems(&self) -> impl Iterator<Item = (SystemHandle, &SystemDescriptor)> {
        self.systems.iter()
    }

    pub fn live_entity_count(&self) -> usize {
        self.live_count
    }

    pub fn allocated_slots(&self) -> usize {
        self.slots.len()
    }

    pub fn swap_buffers(&mut self) {
        for entry in self.storages.values_mut() {
            entry.storage.swap_buffers();
        }
    }

    pub fn for_each(
        &mut self,
        component_ids: &[ComponentId],
        mut f: impl FnMut(&mut ArchetypeStorage),
    ) {
        if component_ids.is_empty() {
            return;
        }

        let mut ids = component_ids.to_vec();
        ids.sort_unstable();
        ids.dedup();

        for entry in self.storages.values_mut() {
            if entry.storage.is_empty() {
                continue;
            }
            let layout_components = entry.storage.plan().layout.components();
            if ids.iter().all(|id| layout_components.contains(id)) {
                f(&mut entry.storage);
            }
        }
    }

    pub fn entity_count(&self) -> usize {
        self.live_count
    }

    pub fn resolve_entity(&self, entity_id: EntityId) -> Option<Entity> {
        let slot = self.slots.get(entity_id as usize)?;
        slot.location.as_ref()?;
        Some(Entity::new(entity_id, slot.generation))
    }

    fn ensure_archetype_exists(&mut self, layout: &ArchetypeLayout) -> Result<(), WorldError> {
        let archetype_id = layout.id();
        if self.storages.contains_key(&archetype_id) {
            return Ok(());
        }

        let plan = plan_archetype(layout.clone(), self.page_budget)?;
        let component_ids: Vec<ComponentId> =
            plan.columns.iter().map(|col| col.component_id).collect();
        let storage = ArchetypeStorage::from_plan(plan);
        self.storages
            .insert(archetype_id, ArchetypeEntry::new(storage));
        for component_id in component_ids {
            let archetypes = self.component_index.entry(component_id).or_default();
            if let Err(pos) = archetypes.binary_search(&archetype_id) {
                archetypes.insert(pos, archetype_id);
            }
        }
        Ok(())
    }

    fn allocate_entity(&mut self) -> Result<(Entity, EntityId), WorldError> {
        let entity_id = if let Some(id) = self.free_list.pop() {
            id
        } else {
            let index = self.slots.len();
            let id = u32::try_from(index).map_err(|_| WorldError::EntityIndexOverflow { index })?;
            self.slots.push(EntitySlot::new());
            id
        };

        let slot_index = entity_id as usize;
        let generation = self
            .slots
            .get(slot_index)
            .map(|slot| slot.generation)
            .ok_or(WorldError::UnknownEntityIndex { entity_id })?;
        let entity = Entity::new(entity_id, generation);
        Ok((entity, entity_id))
    }

    fn record_location(
        &mut self,
        entity_id: EntityId,
        loc: SlotLocation,
    ) -> Result<(), WorldError> {
        let slot = self
            .slots
            .get_mut(entity_id as usize)
            .ok_or(WorldError::UnknownEntityIndex { entity_id })?;
        slot.location = Some(loc);
        Ok(())
    }

    fn finish_despawn(&mut self, entity_id: EntityId) -> Result<(), WorldError> {
        let slot = self
            .slots
            .get_mut(entity_id as usize)
            .ok_or(WorldError::UnknownEntityIndex { entity_id })?;
        debug_assert!(slot.location.is_none());
        slot.generation = slot.generation.wrapping_add(1);
        self.free_list.push(entity_id);
        Ok(())
    }

    fn update_entity_location(
        &mut self,
        entity_id: EntityId,
        archetype: ArchetypeId,
        row: usize,
    ) -> Result<(), WorldError> {
        let slot = self
            .slots
            .get_mut(entity_id as usize)
            .ok_or(WorldError::UnknownEntityIndex { entity_id })?;
        match &mut slot.location {
            Some(loc) => {
                debug_assert_eq!(loc.archetype, archetype);
                loc.row = row;
            }
            None => {
                slot.location = Some(SlotLocation { archetype, row });
            }
        }
        Ok(())
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Position;

    /// A failed tick can leave despawns waiting.
    #[test]
    fn a_cleared_world_forgets_waiting_despawns() {
        let mut world = World::new();
        let at = |x| EntityBuilder::new().with(Position { x, y: 0, z: 0 });
        let old = world.spawn(at(1)).unwrap();
        world.despawn(old).unwrap();
        world.clear();
        world.spawn(at(2)).unwrap();
        world.flush_despawns().unwrap();
        assert_eq!(world.entity_count(), 1);
        assert_eq!(
            world
                .archetypes()
                .map(|(_, s)| s.entity_count())
                .sum::<usize>(),
            1
        );
    }
}
