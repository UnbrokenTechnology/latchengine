//! Public desktop parts and the small Room preset.
//!
//! `Client::run` starts the game on a server thread and shows it through a
//! [`Player`] (`docs/embedded-server.md`).
mod app;
mod client;
mod controls;
mod devices;
mod player;
mod playout;
mod preview;
mod room;
pub use anyhow::Result;
pub use client::Client;
pub use controls::{Binding, Controls};
pub use devices::Devices;
pub use gilrs::Button;
pub use latch_core::{
    character::CharacterSettings, game::Axis, Game, Key, LevelBox, Position, Velocity,
};
pub use latch_render::camera::{Camera, Lighting};
pub use latch_render::scene::{Figure, Joint, Scene, Shape, Side};
pub use latch_services::{
    authority::Authority,
    character::{flat_motor, Jump, Locomotion, Walker},
    intents::{ai, Intent, Recording, Remote, Source, Sources, Timeline, WireIntent},
    server::{Finished, Server, ServerError},
};
pub use player::Player;
pub use room::Room;
pub use winit::keyboard::KeyCode;

mod cues;
mod footsteps;
pub use cues::{Cue, Cues};
pub use footsteps::Footfall;
pub use latch_audio::{Group, Output, Play, Priority, Tone, Volumes};
pub use latch_core::{
    events::{Event, EventId},
    feedback::{Collected, FellOut, Jumped, Landed, Pickup, Returned, Score},
};
pub use latch_render::text::{Anchor, Label};
