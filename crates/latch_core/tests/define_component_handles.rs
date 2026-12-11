//! `define_component!(Type, "Name")` must give each type its own handle
//! (issue #10).

use latch_core::define_component;
use latch_core::ecs::{Component, EntityBuilder, World};
use std::mem::size_of;

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
struct Small {
    value: u8,
}
define_component!(Small, "DefineComponentHandlesSmall");

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
struct Large {
    a: u64,
    b: u64,
}
define_component!(Large, "DefineComponentHandlesLarge");

#[test]
fn two_argument_components_get_distinct_handles() {
    let small = Small::handle();
    let large = Large::handle();

    assert_ne!(small.id, large.id, "each type needs its own component id");
    assert_eq!(small.size, size_of::<Small>());
    assert_eq!(large.size, size_of::<Large>());
    assert_eq!(Small::component_id(), small.id);
    assert_eq!(Large::component_id(), large.id);
}

#[test]
fn two_argument_components_spawn_with_their_own_layout() {
    let mut world = World::new();
    let entity = world
        .spawn(
            EntityBuilder::new()
                .with(Small { value: 7 })
                .with(Large { a: 1, b: 2 }),
        )
        .expect("spawn with two distinct components");

    let loc = world.locate(entity).unwrap();
    let storage = world.storage(loc.archetype).unwrap();
    let large = storage
        .column(Large::component_id())
        .unwrap()
        .slice_read_typed::<Large>(loc.index..loc.index + 1)
        .unwrap()[0];
    let small = storage
        .column(Small::component_id())
        .unwrap()
        .slice_read_typed::<Small>(loc.index..loc.index + 1)
        .unwrap()[0];
    assert_eq!(large, Large { a: 1, b: 2 });
    assert_eq!(small, Small { value: 7 });
}
