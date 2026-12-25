//! Integration tests for the paged ECS storage, driven through the public
//! `World` API the way a game uses it (issue #19).
//!
//! What "correct" means comes from `.github/instructions/ecs.instructions.md`:
//! - every live entity maps to exactly one row, and that row holds its own
//!   components and its own id in the `entity_ids` sidecar;
//! - despawns are batched and applied by `flush_despawns`, by moving the
//!   archetype's global last row into each hole, so every page but the last
//!   stays full and columns, sidecar and both buffers move in lockstep;
//! - generations guard against stale handles once a slot is reused;
//! - ranges never cross a page, and the API says so with an error;
//! - same operations, same result: rows, ids and generations do not depend
//!   on the process or on the page size.
//!
//! Most tests force tiny pages with `PageBudget::with_l2_bytes`, so a few
//! entities already span many pages.

use latch_core::define_component;
use latch_core::ecs::{
    ArchetypeId, ArchetypeLayout, ColumnError, Component, Entity, EntityBuilder, PageBudget,
    StorageError, World, WorldError,
};
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Tag {
    value: u64,
}
define_component!(Tag, 19_001, "PagedStorageTag");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Extra {
    value: u64,
}
define_component!(Extra, 19_002, "PagedStorageExtra");

/// 4 bytes of entity id + 8 of `Tag` = 12 bytes: a 64-byte budget gives
/// 4 rows per page; `Tag + Extra` (20 bytes) gives 2 rows per page.
fn tiny_pages() -> PageBudget {
    PageBudget::with_l2_bytes(NonZeroUsize::new(64).unwrap())
}

fn budget(bytes: usize) -> PageBudget {
    PageBudget::with_l2_bytes(NonZeroUsize::new(bytes).unwrap())
}

fn tag_only(value: u64) -> EntityBuilder {
    EntityBuilder::new().with(Tag { value })
}

fn tag_extra(value: u64) -> EntityBuilder {
    EntityBuilder::new()
        .with(Tag { value })
        .with(Extra { value: !value })
}

/// What the game believes: each live entity's `Tag` and, if it has one, its
/// `Extra`.
type Model = BTreeMap<u64, (Entity, u64, Option<u64>)>;

fn spawn_into(world: &mut World, model: &mut Model, value: u64, with_extra: bool) -> Entity {
    let builder = if with_extra {
        tag_extra(value)
    } else {
        tag_only(value)
    };
    let entity = world.spawn(builder).unwrap();
    let extra = with_extra.then_some(!value);
    assert!(
        model
            .insert(entity.to_bits(), (entity, value, extra))
            .is_none(),
        "spawn returned a handle that is already live: {entity:?}"
    );
    entity
}

fn read_one<T: Component + Copy>(world: &World, archetype: ArchetypeId, row: usize) -> T {
    world
        .storage(archetype)
        .unwrap()
        .column(T::id())
        .unwrap()
        .slice_read_typed::<T>(row..row + 1)
        .unwrap_or_else(|e| panic!("row {row}: {e:?}"))[0]
}

fn read_next_one<T: Component + Copy>(world: &mut World, archetype: ArchetypeId, row: usize) -> T {
    world
        .storage_mut(archetype)
        .unwrap()
        .column_mut(T::id())
        .unwrap()
        .slice_write_typed::<T>(row..row + 1)
        .unwrap()[0]
}

/// The full set of invariants, checked from both sides: model -> rows and
/// rows -> model. Call after `flush_despawns`.
fn assert_consistent(world: &World, model: &Model) {
    assert_eq!(world.live_entity_count(), model.len(), "live count");

    // Model -> storage.
    for &(entity, value, extra) in model.values() {
        let loc = world
            .locate(entity)
            .unwrap_or_else(|e| panic!("{entity:?} is live but locate failed: {e:?}"));
        assert_eq!(loc.generation, entity.generation());
        let storage = world.storage(loc.archetype).unwrap();
        assert_eq!(
            storage.entity_id_at(loc.index).unwrap(),
            entity.index(),
            "{entity:?} -> row {}: sidecar holds another id",
            loc.index
        );
        let tag: Tag = read_one(world, loc.archetype, loc.index);
        assert_eq!(
            tag.value, value,
            "{entity:?}: Tag belongs to another entity"
        );
        let layout = &storage.plan().layout;
        assert_eq!(
            layout.contains(Extra::id()),
            extra.is_some(),
            "{entity:?}: wrong archetype"
        );
        if let Some(extra) = extra {
            let got: Extra = read_one(world, loc.archetype, loc.index);
            assert_eq!(
                got.value, extra,
                "{entity:?}: Extra belongs to another entity"
            );
        }
    }

    // Storage -> model: every row is a live entity of the model, once, and
    // pages are dense (all full but the last).
    let mut rows_total = 0;
    for (archetype, storage) in world.archetypes() {
        let rows = storage.entity_count();
        let rpp = storage.rows_per_page();
        rows_total += rows;
        let id_pages = storage.entity_id_pages();
        assert_eq!(id_pages.flatten().count(), rows, "sidecar length");
        for column in storage.columns() {
            assert_eq!(column.len(), rows, "column and sidecar lengths differ");
            assert_eq!(column.page_count(), rows.div_ceil(rpp), "page count");
            for page in 0..column.page_count() {
                let range = column.page_range(page);
                let expected_len = if page + 1 < column.page_count() {
                    rpp
                } else {
                    rows - page * rpp
                };
                assert_eq!(range.len(), expected_len, "page {page} is not dense");
            }
        }
        for row in 0..rows {
            let id = storage.entity_id_at(row).unwrap();
            let entity = world
                .resolve_entity(id)
                .unwrap_or_else(|| panic!("row {row} holds dead id {id}"));
            assert!(
                model.contains_key(&entity.to_bits()),
                "row {row}: {entity:?} not live"
            );
            let loc = world.locate(entity).unwrap();
            assert_eq!(
                (loc.archetype, loc.index),
                (archetype, row),
                "{entity:?}: two rows"
            );
        }
    }
    assert_eq!(rows_total, model.len(), "rows in storage != live entities");
}

fn archetype_of(world: &World, entity: Entity) -> ArchetypeId {
    world.locate(entity).unwrap().archetype
}

/// Small deterministic generator, so every run takes the same path.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

// ---------------------------------------------------------------- empty

#[test]
fn an_empty_world_has_nothing_to_iterate_flush_or_locate() {
    let mut world = World::with_page_budget(tiny_pages());
    assert_eq!(world.live_entity_count(), 0);
    assert_eq!(world.archetypes().count(), 0);
    world.flush_despawns().unwrap();
    world.swap_buffers();
    let mut visited = 0;
    world.for_each(&[Tag::id()], |_| visited += 1);
    assert_eq!(visited, 0);
    assert!(world.archetypes_with(Tag::id()).is_empty());

    let ghost = Entity::new(0, 0);
    assert!(matches!(
        world.locate(ghost),
        Err(WorldError::UnknownEntity { .. })
    ));
    assert!(matches!(
        world.despawn(ghost),
        Err(WorldError::UnknownEntity { .. })
    ));
    assert_eq!(world.resolve_entity(0), None);

    let layout = ArchetypeLayout::new(vec![Tag::id()]);
    assert!(world.spawn_raw_bulk(&layout, 0, &[&[]]).unwrap().is_empty());
    assert_eq!(world.live_entity_count(), 0);
}

#[test]
fn a_single_entity_lives_at_row_zero_and_leaves_an_empty_archetype() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let e = spawn_into(&mut world, &mut model, 42, false);
    let loc = world.locate(e).unwrap();
    assert_eq!(loc.index, 0);
    assert_consistent(&world, &model);

    world.despawn(e).unwrap();
    world.flush_despawns().unwrap();
    model.clear();
    assert_consistent(&world, &model);

    let storage = world.storage(loc.archetype).unwrap();
    assert!(storage.is_empty());
    assert_eq!(
        storage.columns()[0].page_count(),
        0,
        "empty pages must be released"
    );
    let mut visited = 0;
    world.for_each(&[Tag::id()], |_| visited += 1);
    assert_eq!(visited, 0, "for_each must skip an emptied archetype");

    // The archetype can be refilled.
    let again = spawn_into(&mut world, &mut model, 43, false);
    assert_eq!(world.locate(again).unwrap().index, 0);
    assert_consistent(&world, &model);
}

// ---------------------------------------------------------------- spawning

#[test]
fn spawning_fills_pages_in_order_and_opens_a_new_page_at_each_boundary() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let first = spawn_into(&mut world, &mut model, 0, false);
    let archetype = archetype_of(&world, first);
    let rpp = world.storage(archetype).unwrap().rows_per_page();
    assert_eq!(rpp, 4, "12-byte rows in a 64-byte budget");

    for value in 1..(rpp as u64 * 5 + 1) {
        let e = spawn_into(&mut world, &mut model, value, false);
        // Spawning appends: row = spawn order.
        assert_eq!(world.locate(e).unwrap().index, value as usize);
        let pages = world.storage(archetype).unwrap().columns()[0].page_count();
        assert_eq!(pages, (value as usize + 1).div_ceil(rpp), "after {value}");
    }
    assert_consistent(&world, &model);

    // Per-page views see every row once, in row order.
    let storage = world.storage(archetype).unwrap();
    let pages = storage
        .column(Tag::id())
        .unwrap()
        .pages_read_typed::<Tag>()
        .unwrap();
    let values: Vec<u64> = pages
        .pages()
        .iter()
        .flat_map(|p| p.iter().map(|t| t.value))
        .collect();
    assert_eq!(values, (0..=rpp as u64 * 5).collect::<Vec<_>>());
    for (row, value) in values.iter().enumerate() {
        assert_eq!(pages.get(row).unwrap().value, *value);
    }
}

#[test]
fn ranges_that_cross_a_page_are_refused_not_misread() {
    let mut world = World::with_page_budget(tiny_pages());
    let e = world.spawn(tag_only(0)).unwrap();
    for v in 1..10 {
        world.spawn(tag_only(v)).unwrap();
    }
    let storage = world.storage(archetype_of(&world, e)).unwrap();
    let rpp = storage.rows_per_page();
    let column = storage.column(Tag::id()).unwrap();

    assert!(matches!(
        column.slice_read_typed::<Tag>(rpp - 1..rpp + 1),
        Err(ColumnError::RangeCrossesPage { .. })
    ));
    assert!(matches!(
        column.slice_read_typed::<Tag>(0..11),
        Err(ColumnError::RangeOutOfBounds { .. })
    ));
    assert!(storage.entity_ids_slice(rpp - 1..rpp + 1).is_err());
    // `clamp_to_page` gives the longest valid range from a start.
    assert_eq!(column.clamp_to_page(rpp - 1, 100), rpp - 1..rpp);
    assert_eq!(column.clamp_to_page(2 * rpp, 100), 2 * rpp..10);
    // A wrong type is refused rather than reinterpreted.
    assert!(matches!(
        column.slice_read_typed::<u32>(0..1),
        Err(ColumnError::TypeMismatch { .. })
    ));
}

#[test]
fn a_whole_column_is_read_page_by_page_and_never_as_one_slice() {
    // #87: a whole column of several pages is read through its pages; asking
    // for it as one slice is an error, not "no such archetype".
    let mut world = World::with_page_budget(tiny_pages());
    let e = world.spawn(tag_only(0)).unwrap();
    for v in 1..10 {
        world.spawn(tag_only(v)).unwrap();
    }
    let archetype = archetype_of(&world, e);
    let column = world.storage(archetype).unwrap().column(Tag::id()).unwrap();
    let pages = column.pages_read_typed::<Tag>().unwrap();
    assert!(pages.pages().len() > 1);
    let values: Vec<u64> = pages.pages().iter().flat_map(|p| p.iter().map(|t| t.value)).collect();
    assert_eq!(values, (0..10).collect::<Vec<_>>());
    assert!(matches!(
        column.slice_read_typed::<Tag>(0..10),
        Err(ColumnError::RangeCrossesPage { .. })
    ));
}

#[test]
fn spawn_raw_bulk_across_pages_matches_one_by_one_spawning() {
    let rows = 1_003;
    let tags: Vec<Tag> = (0..rows as u64)
        .map(|value| Tag { value: value * 3 })
        .collect();
    let bytes: Vec<u8> = tags.iter().flat_map(|t| t.value.to_ne_bytes()).collect();
    let layout = ArchetypeLayout::new(vec![Tag::id()]);

    let mut bulk = World::with_page_budget(budget(256));
    // One entity first, so the bulk append starts in the middle of a page.
    let mut model = Model::new();
    spawn_into(&mut bulk, &mut model, 7, false);
    let entities = bulk.spawn_raw_bulk(&layout, rows, &[&bytes]).unwrap();
    for (entity, tag) in entities.iter().zip(&tags) {
        model.insert(entity.to_bits(), (*entity, tag.value, None));
    }
    assert!(bulk.storage(layout.id()).unwrap().rows_per_page() < rows / 10);
    assert_consistent(&bulk, &model);

    let mut single = World::with_page_budget(budget(256));
    single.spawn(tag_only(7)).unwrap();
    for tag in &tags {
        single.spawn(tag_only(tag.value)).unwrap();
    }
    for row in 0..=rows {
        assert_eq!(
            read_one::<Tag>(&bulk, layout.id(), row),
            read_one::<Tag>(&single, layout.id(), row),
            "row {row}"
        );
    }
}

// ---------------------------------------------------------------- despawning

#[test]
fn despawning_every_row_of_a_middle_page_keeps_the_rest() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..20)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    // Page 2 of 5 (rows 8..12) at once.
    for e in &all[8..12] {
        world.despawn(*e).unwrap();
        model.remove(&e.to_bits());
    }
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
    assert_eq!(
        world
            .storage(archetype_of(&world, all[0]))
            .unwrap()
            .columns()[0]
            .page_count(),
        4
    );
}

#[test]
fn despawning_the_whole_last_page_releases_it() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..9)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    let archetype = archetype_of(&world, all[0]);
    assert_eq!(
        world.storage(archetype).unwrap().columns()[0].page_count(),
        3
    );
    world.despawn(all[8]).unwrap();
    model.remove(&all[8].to_bits());
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
    assert_eq!(
        world.storage(archetype).unwrap().columns()[0].page_count(),
        2
    );
    // Rows 0..8 did not move.
    for (row, e) in all[..8].iter().enumerate() {
        assert_eq!(world.locate(*e).unwrap().index, row);
    }
}

#[test]
fn despawning_everything_in_one_batch_across_many_pages() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..37)
        .map(|v| spawn_into(&mut world, &mut model, v, true))
        .collect();
    // Despawn in a scrambled order: the batch must not depend on it.
    let mut rng = Lcg(19);
    let mut order = all.clone();
    for i in (1..order.len()).rev() {
        order.swap(i, rng.below(i + 1));
    }
    for e in order {
        world.despawn(e).unwrap();
    }
    world.flush_despawns().unwrap();
    model.clear();
    assert_consistent(&world, &model);
}

#[test]
fn rows_vacated_by_despawn_are_refilled_by_later_spawns() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..12)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    for e in &all[..6] {
        world.despawn(*e).unwrap();
        model.remove(&e.to_bits());
    }
    world.flush_despawns().unwrap();
    for v in 100..110 {
        spawn_into(&mut world, &mut model, v, false);
    }
    assert_consistent(&world, &model);
    assert_eq!(
        world
            .storage(archetype_of(&world, all[11]))
            .unwrap()
            .entity_count(),
        16
    );
}

#[test]
fn spawns_between_despawn_and_flush_land_in_the_right_rows() {
    // A game queues despawns during the tick and may spawn before the
    // end-of-tick flush; the queued rows must still name the right entities.
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..10)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    for &i in &[1usize, 5, 9] {
        world.despawn(all[i]).unwrap();
        model.remove(&all[i].to_bits());
    }
    for v in 50..57 {
        spawn_into(&mut world, &mut model, v, false);
    }
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
}

#[test]
fn despawns_in_several_archetypes_flush_independently() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let mut all = Vec::new();
    for v in 0..30 {
        all.push(spawn_into(&mut world, &mut model, v, v % 3 == 0));
    }
    assert_eq!(world.archetypes().count(), 2);
    for (i, e) in all.iter().enumerate() {
        if i % 4 == 1 || i % 9 == 0 {
            world.despawn(*e).unwrap();
            model.remove(&e.to_bits());
        }
    }
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
}

// ---------------------------------------------------------------- generations

#[test]
fn a_reused_slot_gets_a_new_generation_and_old_handles_go_stale() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let old = spawn_into(&mut world, &mut model, 1, false);
    let other = spawn_into(&mut world, &mut model, 2, false);

    world.despawn(old).unwrap();
    model.remove(&old.to_bits());
    // Queued: a second despawn of the same handle is refused, not queued twice.
    assert!(world.despawn(old).is_err());
    assert_eq!(world.live_entity_count(), 1);
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
    assert!(matches!(
        world.locate(old),
        Err(WorldError::StaleEntity { .. })
    ));
    assert_eq!(world.resolve_entity(old.index()), None);

    let new = spawn_into(&mut world, &mut model, 3, false);
    assert_eq!(new.index(), old.index(), "freed slot is reused");
    assert_ne!(new.generation(), old.generation());
    assert_ne!(new, old);
    assert_eq!(world.resolve_entity(new.index()), Some(new));

    // The stale handle can neither see nor kill the new occupant.
    assert!(matches!(
        world.locate(old),
        Err(WorldError::StaleEntity { .. })
    ));
    assert!(matches!(
        world.despawn(old),
        Err(WorldError::StaleEntity { .. })
    ));
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
    assert_eq!(
        read_one::<Tag>(
            &world,
            archetype_of(&world, new),
            world.locate(new).unwrap().index
        )
        .value,
        3
    );
    let _ = other;
}

#[test]
fn a_slot_reused_many_times_never_repeats_a_handle() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let keep: Vec<Entity> = (0..6)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut previous = None;
    for round in 0..200u64 {
        let e = spawn_into(&mut world, &mut model, 1_000 + round, round % 2 == 0);
        assert!(seen.insert(e.to_bits()), "handle {e:?} handed out twice");
        if let Some(p) = previous {
            assert!(
                world.locate(p).is_err(),
                "round {round}: {p:?} still locatable"
            );
        }
        world.despawn(e).unwrap();
        model.remove(&e.to_bits());
        world.flush_despawns().unwrap();
        previous = Some(e);
    }
    assert_eq!(world.allocated_slots(), 7, "one slot recycled 200 times");
    assert_consistent(&world, &model);
    let _ = keep;
}

// ---------------------------------------------------------------- moves

/// Move `entity` to the archetype with (or without) `Extra`, the way a game
/// does it with this API: read its components, despawn, spawn the new set.
/// Returns the new handle.
fn move_archetype(world: &mut World, model: &mut Model, entity: Entity, add_extra: bool) -> Entity {
    let loc = world.locate(entity).unwrap();
    let tag: Tag = read_one(world, loc.archetype, loc.index);
    world.despawn(entity).unwrap();
    model.remove(&entity.to_bits());
    spawn_into(world, model, tag.value, add_extra)
}

#[test]
fn moving_entities_between_archetypes_across_page_boundaries() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let mut handles: Vec<Entity> = (0..24)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    // Add Extra to every third entity, remove it again from half of those,
    // flushing between waves as a game does at the end of each tick.
    for wave in 0..3 {
        for i in (wave..handles.len()).step_by(3) {
            let has_extra = model[&handles[i].to_bits()].2.is_some();
            handles[i] = move_archetype(&mut world, &mut model, handles[i], !has_extra);
        }
        world.flush_despawns().unwrap();
        assert_consistent(&world, &model);
    }
    let with_extra = model.values().filter(|(_, _, x)| x.is_some()).count();
    assert_eq!(with_extra, 24, "three waves cover every entity once");
    for i in (0..24).step_by(2) {
        handles[i] = move_archetype(&mut world, &mut model, handles[i], false);
    }
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);
    // The values survived their moves.
    let mut values: Vec<u64> = model.values().map(|(_, v, _)| *v).collect();
    values.sort_unstable();
    assert_eq!(values, (0..24).collect::<Vec<_>>());
}

// ---------------------------------------------------------------- iteration

#[test]
fn for_each_sees_every_matching_row_once_before_and_after_structural_changes() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..41)
        .map(|v| spawn_into(&mut world, &mut model, v, v % 2 == 0))
        .collect();

    let collect = |world: &mut World, ids: &[u32]| {
        let mut seen = Vec::new();
        world.for_each(ids, |storage| {
            let pages = storage
                .column(Tag::id())
                .unwrap()
                .pages_read_typed::<Tag>()
                .unwrap();
            for page in pages.pages() {
                assert!(page.len() <= storage.rows_per_page());
                seen.extend(page.iter().map(|t| t.value));
            }
        });
        seen.sort_unstable();
        seen
    };
    assert_eq!(
        collect(&mut world, &[Tag::id()]),
        (0..41).collect::<Vec<_>>()
    );
    assert_eq!(
        collect(&mut world, &[Extra::id()]),
        (0..41).step_by(2).collect::<Vec<_>>()
    );

    for e in all.iter().step_by(5) {
        world.despawn(*e).unwrap();
        model.remove(&e.to_bits());
    }
    // Despawns are applied at the end of the tick: until the flush, the rows
    // are still there to iterate (and still hold the right data).
    assert_eq!(collect(&mut world, &[Tag::id()]).len(), 41);
    world.flush_despawns().unwrap();
    let expected: Vec<u64> = (0..41).filter(|v| v % 5 != 0).collect();
    assert_eq!(collect(&mut world, &[Tag::id()]), expected);
    assert_eq!(
        collect(&mut world, &[Tag::id(), Extra::id()]),
        expected
            .iter()
            .copied()
            .filter(|v| v % 2 == 0)
            .collect::<Vec<_>>()
    );
    assert_consistent(&world, &model);
}

#[test]
fn writes_made_through_page_views_land_on_the_right_entities() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    for v in 0..23 {
        spawn_into(&mut world, &mut model, v, false);
    }
    // A "system": next = current * 10, page by page.
    world.for_each(&[Tag::id()], |storage| {
        let column = storage.column_mut(Tag::id()).unwrap();
        for page in 0..column.page_count() {
            let range = column.page_range(page);
            let (read, write) = column.slice_rw_typed::<Tag>(range).unwrap();
            for (r, w) in read.iter().zip(write.iter_mut()) {
                w.value = r.value * 10;
            }
        }
    });
    world.swap_buffers();
    for entry in model.values_mut() {
        entry.1 *= 10;
    }
    assert_consistent(&world, &model);
}

// ---------------------------------------------------------------- buffers

#[test]
fn a_new_entity_keeps_its_values_through_a_swap_without_writes() {
    // The next buffer starts as the current value, so a swap with no system
    // writing must not lose or garble anything.
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    for v in 0..13 {
        spawn_into(&mut world, &mut model, v, v % 2 == 1);
    }
    world.swap_buffers();
    assert_consistent(&world, &model);
    world.swap_buffers();
    assert_consistent(&world, &model);
}

#[test]
fn despawn_moves_both_buffers_in_lockstep() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let all: Vec<Entity> = (0..18)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    let archetype = archetype_of(&world, all[0]);

    // Write next = value + 1000 for every row, but do not swap yet.
    {
        let column = world
            .storage_mut(archetype)
            .unwrap()
            .column_mut(Tag::id())
            .unwrap();
        for page in 0..column.page_count() {
            let range = column.page_range(page);
            let (read, write) = column.slice_rw_typed::<Tag>(range).unwrap();
            for (r, w) in read.iter().zip(write.iter_mut()) {
                w.value = r.value + 1_000;
            }
        }
    }
    // The current buffer is untouched until the swap.
    assert_consistent(&world, &model);

    for &i in &[0usize, 3, 4, 9, 16] {
        world.despawn(all[i]).unwrap();
        model.remove(&all[i].to_bits());
    }
    world.flush_despawns().unwrap();
    // Each survivor's next value moved with it.
    for &(entity, value, _) in model.values() {
        let row = world.locate(entity).unwrap().index;
        let next: Tag = read_next_one(&mut world, archetype, row);
        assert_eq!(
            next.value,
            value + 1_000,
            "{entity:?} at row {row}: next buffer out of step"
        );
    }
    world.swap_buffers();
    for entry in model.values_mut() {
        entry.1 += 1_000;
    }
    assert_consistent(&world, &model);
}

// ---------------------------------------------------------------- scale

#[test]
fn many_pages_survive_bulk_spawn_despawn_and_respawn() {
    // 12-byte rows in a 1 KiB budget: 64 rows per page.
    let mut world = World::with_page_budget(budget(1_024));
    let mut model = Model::new();
    let n = 100_000u64;
    let all: Vec<Entity> = (0..n)
        .map(|v| spawn_into(&mut world, &mut model, v, false))
        .collect();
    let archetype = archetype_of(&world, all[0]);
    let storage = world.storage(archetype).unwrap();
    assert_eq!(storage.rows_per_page(), 64);
    assert_eq!(storage.columns()[0].page_count(), (n as usize).div_ceil(64));

    for (i, e) in all.iter().enumerate() {
        if i % 3 == 0 || (40_000..40_500).contains(&i) {
            world.despawn(*e).unwrap();
            model.remove(&e.to_bits());
        }
    }
    world.flush_despawns().unwrap();
    assert_consistent(&world, &model);

    for v in n..n + 30_000 {
        spawn_into(&mut world, &mut model, v, v % 4 == 0);
    }
    assert_consistent(&world, &model);
}

#[test]
fn random_spawn_despawn_churn_stays_consistent_every_tick() {
    let mut world = World::with_page_budget(tiny_pages());
    let mut model = Model::new();
    let mut rng = Lcg(0x19);
    let mut next = 0u64;
    for _tick in 0..300 {
        for _ in 0..rng.below(9) {
            spawn_into(&mut world, &mut model, next, rng.below(3) == 0);
            next += 1;
        }
        let live: Vec<Entity> = model.values().map(|(e, _, _)| *e).collect();
        for _ in 0..rng.below(live.len().min(8) + 1) {
            let e = live[rng.below(live.len())];
            if model.remove(&e.to_bits()).is_some() {
                world.despawn(e).unwrap();
            }
        }
        world.flush_despawns().unwrap();
        assert_consistent(&world, &model);
    }
}

// ---------------------------------------------------------------- determinism

/// Each archetype with its rows as (entity bits, Tag, Extra), in row order.
type Trace = Vec<(ArchetypeId, Vec<(u64, u64, Option<u64>)>)>;

fn layout_trace(world: &World) -> Trace {
    world
        .archetypes()
        .map(|(archetype, storage)| {
            let rows = (0..storage.entity_count())
                .map(|row| {
                    let id = storage.entity_id_at(row).unwrap();
                    let entity = world.resolve_entity(id).unwrap();
                    let tag: Tag = read_one(world, archetype, row);
                    let extra = storage
                        .plan()
                        .layout
                        .contains(Extra::id())
                        .then(|| read_one::<Extra>(world, archetype, row).value);
                    (entity.to_bits(), tag.value, extra)
                })
                .collect();
            (archetype, rows)
        })
        .collect()
}

fn scripted_run(page_budget: PageBudget) -> Vec<Trace> {
    let mut world = World::with_page_budget(page_budget);
    let mut model = Model::new();
    let mut rng = Lcg(0xDE7E_2219);
    let mut next = 0u64;
    let mut traces = Vec::new();
    for _tick in 0..120 {
        for _ in 0..rng.below(12) {
            spawn_into(&mut world, &mut model, next, rng.below(2) == 0);
            next += 1;
        }
        let live: Vec<Entity> = model.values().map(|(e, _, _)| *e).collect();
        for _ in 0..rng.below(live.len().min(10) + 1) {
            let e = live[rng.below(live.len())];
            if model.remove(&e.to_bits()).is_some() {
                world.despawn(e).unwrap();
            }
        }
        world.flush_despawns().unwrap();
        traces.push(layout_trace(&world));
    }
    traces
}

#[test]
fn same_operations_give_the_same_rows_handles_and_values() {
    let reference = scripted_run(tiny_pages());
    for _ in 0..4 {
        assert_eq!(scripted_run(tiny_pages()), reference);
    }
}

#[test]
fn page_size_does_not_change_row_order_handles_or_values() {
    // The swap-remove rule is "global last row into the hole", which does
    // not mention pages: the logical table must be the same at any page size.
    let reference = scripted_run(tiny_pages());
    for bytes in [128, 1_024, 1 << 20] {
        let other = scripted_run(budget(bytes));
        let first_diff = other.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(
            first_diff, None,
            "page budget {bytes}: first differing tick"
        );
    }
}

#[test]
fn storage_errors_name_the_problem() {
    // Out-of-range rows and missing columns come back as errors, not panics.
    let mut world = World::with_page_budget(tiny_pages());
    let e = world.spawn(tag_only(1)).unwrap();
    let storage = world.storage(archetype_of(&world, e)).unwrap();
    assert!(matches!(
        storage.entity_id_at(1),
        Err(StorageError::EntityPool(_))
    ));
    assert!(matches!(
        storage.column(Extra::id()),
        Err(StorageError::ColumnMissing { .. })
    ));
}
