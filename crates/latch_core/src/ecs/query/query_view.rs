use super::ViewSource;
use crate::ecs::{ColumnError, Component, ComponentId};

/// An index over all entities that have component `T`, built anew at the
/// start of every tick for the systems that query it
/// ([`QueryViews`](super::QueryViews)).
///
/// The contract that keeps ticks reproducible: what a query answers, and in
/// which order, depends only on the components and keys of the entities.
/// Not on the order of rows, on threads, on earlier ticks (keep memory, not
/// values), or on entities too far away to be in the answer: on another
/// server those may be missing.
pub trait QueryView<T: Component>: Send + Sync + 'static {
    /// Components read besides `T`.
    fn also_reads(&self) -> Vec<ComponentId> {
        Vec::new()
    }

    fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError>;
}
