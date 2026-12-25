// mod.rs - Storage module exports

mod archetype_storage;
mod column;
mod macros;
mod paged_slices;
mod paged_slices_mut;
mod tile_mut;

pub(crate) use archetype_storage::ComponentColumn;
pub use archetype_storage::{
    plan_archetype, ArchetypePlan, ArchetypeStorage, ColumnError, PageBudget, PlanError, Revision,
    StorageError,
};
pub use column::Column;
pub use paged_slices::{PageIter, PagedSlices, Pages};
pub use paged_slices_mut::PagedSlicesMut;
pub use tile_mut::TileMut;
