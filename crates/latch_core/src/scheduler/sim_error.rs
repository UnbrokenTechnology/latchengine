use super::{AccessError, Key, SystemError};
use crate::ecs::{
    ColumnError, ComponentId, EntityBuilderError, LayoutError, StorageError, WorldError,
};
use thiserror::Error;

/// Why a simulation call failed. After a failed `tick` the state is part
/// way through the tick: restore a snapshot before going on.
#[derive(Debug, Error)]
pub enum SimError {
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Column(#[from] ColumnError),
    #[error(transparent)]
    Builder(#[from] EntityBuilderError),
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error("snapshot is malformed: {reason}")]
    BadSnapshot { reason: String },
    #[error("system '{name}' failed: {source}")]
    System { name: String, source: SystemError },
    #[error("an entity with key {key:?} already exists here")]
    DuplicateKey { key: Key },
    #[error("no owned entity has key {key:?}")]
    UnknownKey { key: Key },
    #[error("border copy {key:?} is also owned by this simulation")]
    GhostIsOwned { key: Key },
    #[error("input for entity {key:?} sets component {component}, which it does not have")]
    InputComponentMissing { key: Key, component: ComponentId },
    #[error("tick {tick} is not in the history (oldest tick held: {oldest:?})")]
    TickNotHeld { tick: u64, oldest: Option<u64> },
    /// A neighbour ended or failed. Between ticks the state is whole, but
    /// nobody simulates that server's part of the world any more.
    #[error("a neighbouring server is gone")]
    NeighbourGone,
    #[error("the servers are not at the same point: {reason}")]
    OutOfStep { reason: String },
    #[error("border exchange failed: {0}")]
    Exchange(#[source] SystemError),
    #[error("a game with neighbours runs tick by tick with them: use step, not advance")]
    AdvanceWithNeighbours,
}
