use super::system::SystemCode;
use super::DeclaredStream;
use crate::ecs::query::ViewId;
use crate::ecs::ComponentId;

/// A system after validation, with normalized access lists.
pub(crate) struct CompiledSystem {
    pub name: String,
    /// Read-only components of its own rows (sorted, none also written).
    pub reads: Vec<ComponentId>,
    /// Written components of its own rows (sorted, deduplicated).
    pub writes: Vec<ComponentId>,
    /// Components read on other entities, by key or through a view (sorted,
    /// deduplicated).
    pub lookups: Vec<ComponentId>,
    /// Views it may ask.
    pub queries: Vec<ViewId>,
    /// Random streams it rolls.
    pub streams: Vec<DeclaredStream>,
    /// Components a row must have: reads and writes (sorted).
    pub filter: Vec<ComponentId>,
    pub code: SystemCode,
}
