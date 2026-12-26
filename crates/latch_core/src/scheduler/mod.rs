//! The system scheduler: runs game logic as a pure function of the previous
//! state and the tick's inputs, so that ticks can be replayed, rolled back,
//! re-simulated, and split across servers.
//!
//! Concepts (see `docs/system-scheduler.md`):
//!
//! * [`Key`]: the stable identity of an entity (never a slot or row).
//! * [`System`]: a name, the components it reads, writes and looks up on
//!   other entities, and its code: a function over tiles of rows ([`Chunk`])
//!   or, for whole-world code such as collision, a function of the world.
//! * [`RandomStream`]: one reason to roll random numbers, declared by the
//!   one system that rolls it.
//! * [`Schedule`]: systems in order. Their result is the same as running
//!   them one after another in that order; the schedule groups independent
//!   systems into stages that run in parallel, and rejects at build time
//!   what it cannot run deterministically.
//! * [`Simulation`]: one server's owned entities, its read-only border
//!   copies of other servers' entities, and the schedule. `tick(inputs)`
//!   advances it; `save`/`restore`, `take`/`insert` (hand-over) and
//!   `set_ghosts` (border copies) are what the network layer uses between
//!   ticks.
//! * [`History`]: the start-of-tick states of the last [`ROLLBACK_TICKS`]
//!   ticks. `Game` keeps one and re-runs from the tick of a late input
//!   (`docs/rollback.md`).
//!
//! * [`StateFrame`] and [`View`]: the state a server hands to its clients
//!   after a tick, and the client's read-only copy of it
//!   (`docs/embedded-server.md`).
//! * [`Neighbors`]: the other servers of the same world, asked by `Game`
//!   before every tick (`docs/border-exchange.md`).
//!
//! What the result depends on: the state at the start of the tick, the
//! [`TickInputs`], the tick number and the seed ([`TickInfo`]). It does not
//! depend on threads, archetype or row order, entity slots, or which
//! server holds which entity, as long as each server has border copies of
//! every entity its systems look up.

mod access_error;
mod by_tick;
mod chunk;
mod command;
mod compiled_system;
mod entity_batch;
mod entity_record;
mod history;
mod key;
mod key_index;
mod neighbors;
mod query_access;
mod random_stream;
mod relation_owner;
mod schedule;
mod schedule_error;
mod sim_error;
mod simulation;
mod snapshot;
mod stage_runner;
mod state_frame;
mod state_hash;
mod system;
mod tick_info;
mod tick_inputs;
mod view;

pub use access_error::AccessError;
pub use chunk::Chunk;
pub(crate) use command::SpawnLog;
pub use entity_batch::EntityBatch;
pub(crate) use entity_record::value_of;
pub use entity_record::EntityRecord;
pub use history::{History, ROLLBACK_TICKS};
pub(crate) use key::mix;
pub use key::{Key, KEY_COMPONENT_ID};
pub use neighbors::{Neighbors, Proposal};
pub(crate) use random_stream::DeclaredStream;
pub use random_stream::{RandomStream, Rolls};
pub use relation_owner::relation_owner;
pub use schedule::Schedule;
pub use schedule_error::ScheduleError;
pub use sim_error::SimError;
pub use simulation::Simulation;
pub use snapshot::Snapshot;
pub use state_frame::StateFrame;
pub use system::{System, SystemError, WorldOutput};
pub use tick_info::TickInfo;
pub use by_tick::{ByTick, InputLog};
pub use tick_inputs::TickInputs;
pub use view::View;
