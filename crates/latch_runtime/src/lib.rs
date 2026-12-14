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
pub use latch_render::scene::{Scene, Shape};
pub use latch_services::{
    character::{flat_motor, walking_game, Jump, Locomotion, Walker},
    intents::{ai, Intent, Recording, Remote, Source, Sources, Timeline, WireIntent},
};
pub use room::Room;
pub use winit::keyboard::KeyCode;
