//! Latch Network Layer
//!
//! The connection between a server and its clients, and between the servers
//! of one world: cells, their owners, hand-over and border copies
//! (`docs/border-exchange.md`). Finding and replacing servers is a stub.

pub mod authority;
pub mod cell;
pub mod discovery;
pub mod exchange;
pub mod in_process;
pub mod placed;
pub mod territory;
pub mod transport;

/// Network protocol version
pub const PROTOCOL_VERSION: u32 = 1;

/// Cell ID (spatial partition identifier)
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct CellId(pub u64);

/// Server node ID
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);
