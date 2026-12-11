//! Despawning from an archetype that spans several pages must keep every
//! live entity's row, its components and the `entity_ids` sidecar in step
//! (issue #7).

use latch_core::define_component;
use latch_core::ecs::{Entity, PageBudget, World};
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Tag {
    value: u64,
}
define_component!(Tag, 7_001, "DespawnAcrossPagesTag");

/// 4 bytes of entity id + 8 bytes of `Tag` = 12 bytes per row; a 64-byte
/// budget gives 4 rows per page.
fn small_page_world() -> World {
    World::with_page_budget(PageBudget::with_l2_bytes(NonZeroUsize::new(64).unwrap()))
}

fn spawn_tagged(world: &mut World, value: u64) -> Entity {
    latch_core::spawn!(world, Tag { value })
}

/// Every live entity must find its own id and its own `Tag` at the row
/// `locate()` gives, and the storage must hold exactly the live entities.
fn assert_consistent(world: &World, live: &[(Entity, u64)]) {
    assert_eq!(world.live_entity_count(), live.len());
    for &(entity, value) in live {
        let loc = world.locate(entity).expect("live entity must be locatable");
        let storage = world.storage(loc.archetype).expect("archetype exists");
        assert_eq!(
            storage.entity_count(),
            live.len(),
            "storage row count must equal live entities"
        );
        let id_at_row = storage
            .entity_id_at(loc.index)
            .unwrap_or_else(|e| panic!("{entity:?} -> row {}: sidecar error {e:?}", loc.index));
        assert_eq!(id_at_row, entity.index(), "{entity:?} -> row {}: sidecar holds another id", loc.index);
        let tag = storage
            .column(Tag::component_id())
            .unwrap()
            .slice_read_typed::<Tag>(loc.index..loc.index + 1)
            .unwrap_or_else(|e| panic!("{entity:?} -> row {}: column error {e:?}", loc.index))[0];
        assert_eq!(tag.value, value, "{entity:?} -> row {}: column holds another entity's data", loc.index);
    }
}

#[test]
fn despawn_in_first_page_keeps_rows_consistent() {
    let mut world = small_page_world();
    let mut live: Vec<(Entity, u64)> = (0..10).map(|v| (spawn_tagged(&mut world, v), v)).collect();
    let loc = world.locate(live[0].0).unwrap();
    assert!(
        world.storage(loc.archetype).unwrap().rows_per_page() < 10,
        "test needs an archetype with more than one page"
    );

    // The reproduction from #7: despawn entity 1 of 10.
    let (victim, _) = live.remove(1);
    world.despawn(victim).unwrap();
    world.flush_despawns().unwrap();

    assert_consistent(&world, &live);
}

#[test]
fn mixed_despawns_across_pages_keep_rows_consistent() {
    let mut world = small_page_world();
    let mut live: Vec<(Entity, u64)> = Vec::new();
    let mut next_value = 0u64;
    // Small deterministic LCG, so the test needs no dependency and always
    // runs the same sequence.
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut rand = |bound: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) as usize) % bound
    };

    for _round in 0..50 {
        for _ in 0..(1 + rand(12)) {
            live.push((spawn_tagged(&mut world, next_value), next_value));
            next_value += 1;
        }
        // Despawn several entities per round, from any page, in one batch.
        for _ in 0..rand(live.len().min(9) + 1) {
            let (victim, _) = live.swap_remove(rand(live.len()));
            world.despawn(victim).unwrap();
        }
        world.flush_despawns().unwrap();
        assert_consistent(&world, &live);
    }
}

#[test]
fn despawn_chain_within_one_batch() {
    // Rows 0 and 3 of 5: row 4 moves into 3, then row 3 (the same entity)
    // moves into 0. The moved entity must end up at row 0.
    let mut world = small_page_world();
    let mut live: Vec<(Entity, u64)> = (0..5).map(|v| (spawn_tagged(&mut world, v), v)).collect();
    let (b, _) = live.remove(3);
    let (a, _) = live.remove(0);
    world.despawn(a).unwrap();
    world.despawn(b).unwrap();
    world.flush_despawns().unwrap();

    assert_consistent(&world, &live);
}
