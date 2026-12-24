use crate::ecs::ComponentId;
use thiserror::Error;

/// Why a schedule could not be built. Every rule the scheduler relies on
/// for determinism is checked here, before the first tick.
#[derive(Debug, Error)]
pub enum ScheduleError {
    #[error("two systems are named '{name}'")]
    DuplicateName { name: String },
    #[error("system '{name}' has no code: call `each` or `run_world`")]
    NoCode { name: String },
    #[error("system '{name}' declares no component it reads or writes")]
    EmptyAccess { name: String },
    #[error("system '{name}' declares a write to `Key`, which never changes")]
    WritesKey { name: String },
    #[error("system '{name}' writes {count} components; at most 64 are supported")]
    TooManyWrites { name: String, count: usize },
    #[error("system '{system}' queries {view} of component {component}, which is not registered")]
    UnknownView {
        system: String,
        view: &'static str,
        component: ComponentId,
    },
    #[error(
        "random streams {first} and {second} both have number {id}, so they would \
         roll the same numbers; give one of them another number"
    )]
    StreamNumberTaken {
        id: u32,
        first: &'static str,
        second: &'static str,
    },
    #[error(
        "systems '{first}' and '{second}' both roll random stream {stream}, so they \
         would roll the same numbers for an entity; give each its own stream"
    )]
    StreamShared {
        stream: &'static str,
        first: String,
        second: String,
    },
    #[error(
        "system '{system}' looks up component {component} on other entities, but \
         '{writer}' writes it earlier in the tick. Border copies from other servers \
         hold only the state at the start of the tick, so this read would differ \
         between one server and several. Move '{system}' before '{writer}' (it then \
         reads the previous tick's value) or have it read only its own rows."
    )]
    LookupAfterWrite {
        system: String,
        component: ComponentId,
        writer: String,
    },
}
