//! Key -> local entity handle, for one world. Lookup only: it is never
//! iterated, so its (hash) order cannot reach a result.

use super::key::{mix, Key};
use crate::ecs::{ColumnError, Component, Entity, World};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default)]
pub(crate) struct KeyHasher(u64);

impl Hasher for KeyHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = mix(self.0 ^ u64::from(b));
        }
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.0 = mix(self.0 ^ value);
    }
}

pub(crate) type KeyIndex = HashMap<Key, Entity, BuildHasherDefault<KeyHasher>>;

/// One world and its key index.
#[derive(Clone, Copy)]
pub(crate) struct KeyedWorld<'a> {
    pub world: &'a World,
    pub keys: &'a KeyIndex,
}

impl<'a> KeyedWorld<'a> {
    /// Current value of `T` on the entity `key`, if the entity is in this
    /// world and has `T`.
    pub fn get<T: Component>(&self, key: Key) -> Result<Option<&'a T>, ColumnError> {
        let Some(&entity) = self.keys.get(&key) else {
            return Ok(None);
        };
        let Ok(loc) = self.world.locate(entity) else {
            return Ok(None);
        };
        let Some(storage) = self.world.storage(loc.archetype) else {
            return Ok(None);
        };
        let Ok(column) = storage.column(T::id()) else {
            return Ok(None);
        };
        Ok(column
            .slice_read_typed::<T>(loc.index..loc.index + 1)?
            .first())
    }
}
