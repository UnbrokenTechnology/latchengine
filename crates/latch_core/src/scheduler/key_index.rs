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

type KeyMap = HashMap<Key, Entity, BuildHasherDefault<KeyHasher>>;

/// A map that asks for memory only when it holds more keys than ever.
///
/// A key that is removed leaves a mark in its place. When marks fill a hash
/// map up, it clears them where they are, but only if its keys take at most
/// half of its room. Otherwise it moves to a new, larger memory, and that
/// can be long after entities began to come and go. So there is always room
/// for twice the keys.
#[derive(Default)]
pub(crate) struct KeyIndex {
    map: KeyMap,
    /// `map` has room for twice so many.
    room: usize,
}

impl std::ops::Deref for KeyIndex {
    type Target = KeyMap;

    #[inline]
    fn deref(&self) -> &KeyMap {
        &self.map
    }
}

impl KeyIndex {
    pub fn insert(&mut self, key: Key, entity: Entity) -> Option<Entity> {
        self.reserve(1);
        self.map.insert(key, entity)
    }

    pub fn remove(&mut self, key: &Key) -> Option<Entity> {
        self.map.remove(key)
    }

    /// Hold nothing, and keep the memory.
    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn reserve(&mut self, more: usize) {
        let keys = self.map.len() + more;
        if keys > self.room {
            self.map.reserve(2 * keys - self.map.len());
            self.room = self.map.capacity() / 2;
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_that_come_and_go_ask_for_no_new_memory() {
        for most in [1, 3, 7, 14, 28, 100, 900] {
            let mut index = KeyIndex::default();
            let entity = Entity::new(1, 1);
            (0..most).for_each(|key| assert!(index.insert(Key(key), entity).is_none()));
            // Never more than all of the memory, marks or not.
            let memory = index.map.capacity();
            for key in most..most + 20_000 {
                assert!(index.remove(&Key(key - most)).is_some());
                assert!(index.insert(Key(key), entity).is_none());
                assert!(index.map.capacity() <= memory, "{most} keys");
            }
        }
    }
}
