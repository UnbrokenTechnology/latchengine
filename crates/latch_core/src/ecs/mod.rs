//! Entity Component System core types.
//!
//! This module is being rewritten to follow the updated ECS design
//! documented in `.github/instructions/ecs.instructions.md`. The goal
//! is to provide cache-efficient, deterministic storage with rich
//! runtime metadata for both Rust and scripted components. The current
//! contents focus on foundational building blocks (components,
//! entities, archetype layout). Higher-level systems such as storage
//! and world management will be reintroduced in subsequent iterations.

mod archetype;
mod builder;
mod component;
mod entity;
mod layout;
pub mod query;
mod raw_field;
pub mod storage;
mod system_descriptor;
mod system_handle;
mod system_registration_error;
mod system_registry;
mod world;

pub(crate) use archetype::archetype_id;
pub use archetype::{ArchetypeId, ArchetypeLayout};
pub(crate) use builder::Part;
pub use builder::{EntityBuilder, EntityBuilderError};
pub(crate) use component::with_meta;
pub use component::{
    __ComponentOnceCell, handle_of_name, meta_of, meta_of_name, register_component,
    register_component_with_id, register_external_component_with_fields,
    try_register_external_component, Component, ComponentHandle, ComponentId, ComponentMeta,
    FieldMeta,
};
pub use entity::{Entity, EntityId, EntityLoc, Generation};
pub use layout::{
    check_values, layout_hash, outside_codec, padding_bytes, raw_codec, LayoutError, RawCodec,
    SavedLayout,
};
pub use query::{
    QueryRegistry, RelationAccelerator, RelationBuffer, RelationIter, RelationPayloadRange,
    RelationRecord, RelationType, SpatialHashConfig, SpatialHashGrid,
};
pub use raw_field::{__field_size, RawField};
pub use storage::{
    plan_archetype, ArchetypePlan, ArchetypeStorage, ColumnError, PageBudget, PagedSlices,
    PagedSlicesMut, PlanError, Revision, StorageError, TileMut,
};
pub use system_descriptor::SystemDescriptor;
pub use system_handle::SystemHandle;
pub use system_registration_error::SystemRegistrationError;
pub(crate) use system_registry::SystemRegistry;
pub use world::{World, WorldError};

/// Spawn an entity into the world using builder-style component construction.
#[macro_export]
macro_rules! spawn {
    ($world:expr $(, $component:expr)+ $(,)?) => {{
        let builder = {
            let mut builder = $crate::ecs::EntityBuilder::new();
            $(
                builder = builder.with($component);
            )+
            builder
        };
        $world
            .spawn(builder)
            .expect("failed to spawn entity")
    }};
}
