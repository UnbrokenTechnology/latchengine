//! Errors of the region resolver.

use crate::ecs::{ColumnError, StorageError};
use super::{DistanceLink, SphereBody};
use crate::scheduler::Key;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResolverError {
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    #[error("column: {0}")]
    Column(#[from] ColumnError),
    #[error("world has {rows} matching rows; the resolver indexes rows with u32")]
    TooManyRows { rows: usize },
    #[error("diameter must be positive, got {0}")]
    BadDiameter(i32),
    #[error("order_free needs a Key on every grain")]
    MissingKey,
    #[error("border copies need ResolverConfig::order_free")]
    CopiesNeedOrderFree,
    #[error("SphereBody and DistanceLink need ResolverConfig::order_free: the default solver knows only equal spheres")]
    BodiesNeedOrderFree,
    #[error("a sphere needs a diameter and a mass of at least 1; {key:?} has {shape:?}")]
    BadBody { key: Key, shape: SphereBody },
    #[error("a link needs two different spheres and a length of at least 1; {key:?} is {link:?}")]
    BadLink { key: Key, link: DistanceLink },
}
