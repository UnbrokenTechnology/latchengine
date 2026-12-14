//! Public desktop parts and the small Room preset.
mod app;
mod client;
mod controls;
mod devices;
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
    character::{flat_motor, Jump, Locomotion, Walker},
    intents::{ai, Intent, Recording, Remote, Source, Sources, Timeline, WireIntent},
};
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
