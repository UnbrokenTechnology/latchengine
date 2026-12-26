use super::Key;
use crate::ecs::query::in_meters;
use crate::ecs::{ColumnError, ComponentId};
use thiserror::Error;

/// A system used a component in a way it did not declare, or a spawn failed.
#[derive(Debug, Error)]
pub enum AccessError {
    #[error("system '{system}' reads component {component} without declaring it")]
    UndeclaredRead {
        system: String,
        component: ComponentId,
    },
    #[error("system '{system}' writes component {component} without declaring it")]
    UndeclaredWrite {
        system: String,
        component: ComponentId,
    },
    #[error("system '{system}' looks up component {component} without declaring it")]
    UndeclaredLookup {
        system: String,
        component: ComponentId,
    },
    #[error("system '{system}' queries {view} of component {component} without declaring it")]
    UndeclaredQuery {
        system: String,
        view: &'static str,
        component: ComponentId,
    },
    #[error("system '{system}' rolls random stream {stream} without declaring it")]
    UndeclaredStream {
        system: String,
        stream: &'static str,
    },
    #[error("system '{system}' took the write view of component {component} twice in one chunk")]
    WriteTakenTwice {
        system: String,
        component: ComponentId,
    },
    #[error("system '{system}': row {row} is outside the chunk of {len} rows")]
    RowOutOfChunk {
        system: String,
        row: usize,
        len: usize,
    },
    #[error("system '{system}': {source}")]
    Column { system: String, source: ColumnError },
    #[error(
        "the body of {key:?} is {} wide, but the widest of this game is {}. State the limits of \
         its world with Schedule::with_limits", in_meters(*width), in_meters(*widest)
    )]
    BodyTooWide { key: Key, width: i64, widest: i64 },
}
