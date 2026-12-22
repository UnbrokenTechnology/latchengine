//! Interfaces to services outside the engine.
//!
//! One generic interface per service, implemented for each platform that
//! offers it, so that a game says "add achievements" once and it works
//! everywhere: Steam, Xbox and others. Today there are only placeholders for
//! saves and settings.
//!
//! What belongs elsewhere: the server, input sources and everything else of
//! networking in `latch_net`, game rules in `latch_core`.

pub mod save;
pub mod settings;
