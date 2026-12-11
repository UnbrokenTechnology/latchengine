//! Archetype order and ids must not depend on the process (issue #13):
//! same program, same order, in every run and every build.

use latch_core::define_component;
use latch_core::ecs::{ArchetypeId, ArchetypeLayout, ComponentId, Entity, EntityBuilder, World};

#[derive(Clone, Copy)]
#[repr(C)]
struct A(u32);
define_component!(A, 13_001, "StableOrderA");
#[derive(Clone, Copy)]
#[repr(C)]
struct B(u32);
define_component!(B, 13_002, "StableOrderB");
#[derive(Clone, Copy)]
#[repr(C)]
struct C(u32);
define_component!(C, 13_003, "StableOrderC");
#[derive(Clone, Copy)]
#[repr(C)]
struct D(u32);
define_component!(D, 13_004, "StableOrderD");

/// Spawn one entity in each of five archetypes that all contain `A`.
fn spawn_five_archetypes(world: &mut World) -> Vec<Entity> {
    let builders = [
        EntityBuilder::new().with(A(0)),
        EntityBuilder::new().with(A(1)).with(B(1)),
        EntityBuilder::new().with(A(2)).with(C(2)),
        EntityBuilder::new().with(A(3)).with(B(3)).with(C(3)),
        EntityBuilder::new().with(A(4)).with(D(4)),
    ];
    builders
        .into_iter()
        .map(|builder| world.spawn(builder).unwrap())
        .collect()
}

fn for_each_order(world: &mut World) -> Vec<ArchetypeId> {
    let mut order = Vec::new();
    world.for_each(&[A::component_id()], |storage| order.push(storage.plan().layout.id()));
    order
}

#[test]
fn for_each_visits_archetypes_in_ascending_id_order_in_every_world() {
    // `HashMap` seeds each map differently, so on a hash-ordered world some
    // of these 32 worlds iterate in another order.
    for _ in 0..32 {
        let mut world = World::new();
        spawn_five_archetypes(&mut world);
        let order = for_each_order(&mut world);
        assert_eq!(order.len(), 5);
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(order, sorted, "for_each must visit archetypes by ascending ArchetypeId");
        assert_eq!(
            world.archetypes_with(A::component_id()),
            sorted.as_slice(),
            "archetypes_with must use the same order as for_each"
        );
    }
}

#[test]
fn despawn_flush_reuses_entity_slots_in_the_same_order_in_every_world() {
    // `flush_despawns` walks the archetypes; the order decides which freed
    // entity index the next spawn reuses.
    let mut reference: Option<Vec<u32>> = None;
    for _ in 0..32 {
        let mut world = World::new();
        let entities = spawn_five_archetypes(&mut world);
        for &entity in &entities {
            world.despawn(entity).unwrap();
        }
        world.flush_despawns().unwrap();
        let reused: Vec<u32> = (0..5)
            .map(|i| world.spawn(EntityBuilder::new().with(A(i))).unwrap().index())
            .collect();
        match &reference {
            None => reference = Some(reused),
            Some(expected) => assert_eq!(&reused, expected, "slot reuse order differs between worlds"),
        }
    }
}

#[test]
fn archetype_id_is_a_fixed_engine_owned_hash() {
    // FNV-1a 64 over the sorted component ids as little-endian u32. Changing
    // this value changes every saved or sent ArchetypeId.
    let ids: Vec<ComponentId> = vec![3, 1, 2];
    assert_eq!(ArchetypeLayout::new(ids).id(), 0xfd1f_0f43_81eb_0395);
    assert_eq!(ArchetypeLayout::new(vec![]).id(), 0xcbf2_9ce4_8422_2325);
}
