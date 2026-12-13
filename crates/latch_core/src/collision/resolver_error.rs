//! Errors of the region resolver.

use crate::ecs::{ColumnError, StorageError};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResolverError {
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    #[error("column: {0}")]
    Column(#[from] ColumnError),
    #[error("archetype has {rows} rows; the resolver indexes rows with u32")]
    TooManyRows { rows: usize },
    #[error("diameter must be positive, got {0}")]
    BadDiameter(i32),
    #[error("order_free needs a Key on every grain")]
    MissingKey,
    #[error("border copies need ResolverConfig::order_free")]
    CopiesNeedOrderFree,
}
