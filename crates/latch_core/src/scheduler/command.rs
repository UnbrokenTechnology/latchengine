//! Structural changes recorded during a tick and applied at its end.

use super::Key;
use crate::ecs::EntityBuilder;

pub(crate) enum Command {
    Despawn(Key),
    Spawn(Key, EntityBuilder),
}

impl Command {
    pub(crate) fn key(&self) -> Key {
        match self {
            Command::Despawn(key) | Command::Spawn(key, _) => *key,
        }
    }
}
