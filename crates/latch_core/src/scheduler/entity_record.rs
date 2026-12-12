//! One entity as bytes, for hand-overs and border copies.

use super::Key;
use crate::ecs::{Component, ComponentId};

/// An entity's key and the current value of each of its components, in
/// component id order (`Key` itself not included). This is what one server
/// sends another when it hands an entity over or sends a border copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntityRecord {
    pub key: Key,
    pub components: Vec<(ComponentId, Vec<u8>)>,
}

impl EntityRecord {
    /// The value of `T`, if the entity has it.
    pub fn get<T: Component + Copy>(&self) -> Option<T> {
        let (_, bytes) = self.components.iter().find(|(id, _)| *id == T::id())?;
        if bytes.len() != std::mem::size_of::<T>() {
            return None;
        }
        // SAFETY: the length matches `T`, components are plain data and
        // `read_unaligned` needs no alignment.
        Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<T>()) })
    }
}
