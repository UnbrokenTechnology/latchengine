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
        value_of(bytes)
    }
}

/// The `T` these bytes are, if there are as many as it has.
pub(crate) fn value_of<T: Component + Copy>(bytes: &[u8]) -> Option<T> {
    if bytes.len() != std::mem::size_of::<T>() || crate::ecs::raw_codec(T::id()).is_err() {
        return None;
    }
    // SAFETY: `bytes` holds exactly `size_of::<T>()` initialized bytes
    // and `read_unaligned` needs no alignment. `T` has a raw codec:
    // plain data with no declared padding, so no field owns a resource
    // a forged copy could double-free. What remains on the caller (as
    // for every component reached by raw bytes, see `ecs::layout`): a
    // component carried raw must be valid for every bit pattern (no
    // `bool`, `char`, enum or reference fields).
    Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<T>()) })
}
