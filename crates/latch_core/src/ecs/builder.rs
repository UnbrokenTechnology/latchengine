use crate::ecs::{outside_codec, Component, ComponentId, LayoutError};
use std::{mem, ptr, sync::Mutex};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EntityBuilderError {
    #[error("component id {component_id} is not registered")]
    ComponentNotRegistered { component_id: ComponentId },
    #[error(
        "component id {component_id} expects stride {expected} bytes but received {actual} bytes"
    )]
    StrideMismatch {
        component_id: ComponentId,
        expected: usize,
        actual: usize,
    },
    #[error(transparent)]
    Layout(#[from] LayoutError),
}

/// The components of an entity to spawn.
///
/// Its memory is used again: once as many builders were in use together as
/// ever are, and the largest entity was built, building asks for none.
pub struct EntityBuilder {
    memory: Memory,
}

/// Where a component's value lies in a list of bytes.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Part {
    pub component: ComponentId,
    pub at: usize,
    pub len: usize,
}

#[derive(Default)]
struct Memory {
    /// In ascending component order, each component once.
    parts: Vec<Part>,
    bytes: Vec<u8>,
}

impl Memory {
    fn make_room(&mut self, (parts, bytes): (usize, usize)) {
        self.parts.reserve_exact(parts - self.parts.len());
        self.bytes.reserve_exact(bytes - self.bytes.len());
    }
}

/// Memory of builders that are gone. Shared by all threads: a builder may
/// end on another thread than it began, and a thread that builds its first
/// entity late must find memory too.
struct Pool {
    /// Empty, each with `room`.
    spare: Vec<Memory>,
    made: usize,
    /// Parts and bytes of the largest entity so far.
    room: (usize, usize),
}

static POOL: Mutex<Pool> = Mutex::new(Pool {
    spare: Vec::new(),
    made: 0,
    room: (8, 128),
});

impl Pool {
    fn take(&mut self) -> Memory {
        if self.spare.is_empty() {
            // At first some for every thread, then as many again.
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
            let more = self.made.max(4 * threads);
            self.made += more;
            self.spare.reserve_exact(self.made);
            for _ in 0..more {
                let mut memory = Memory::default();
                memory.make_room(self.room);
                self.spare.push(memory);
            }
        }
        self.spare.pop().unwrap_or_default()
    }

    fn give_back(&mut self, mut memory: Memory) {
        memory.parts.clear();
        memory.bytes.clear();
        let (parts, bytes) = (memory.parts.capacity(), memory.bytes.capacity());
        if parts > self.room.0 || bytes > self.room.1 {
            self.room = (parts.max(self.room.0), bytes.max(self.room.1));
            for other in &mut self.spare {
                other.make_room(self.room);
            }
        }
        memory.make_room(self.room);
        self.spare.push(memory);
    }
}

impl Default for EntityBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for EntityBuilder {
    fn drop(&mut self) {
        let memory = mem::take(&mut self.memory);
        POOL.lock()
            .unwrap_or_else(|e| e.into_inner())
            .give_back(memory);
    }
}

impl EntityBuilder {
    /// Create a new empty builder.
    pub fn new() -> Self {
        let memory = POOL.lock().unwrap_or_else(|e| e.into_inner()).take();
        Self { memory }
    }

    /// The place for `len` bytes of a component, all zero. Setting a
    /// component again replaces it.
    fn place(&mut self, component: ComponentId, len: usize) -> &mut [u8] {
        let Memory { parts, bytes } = &mut self.memory;
        let found = parts.binary_search_by_key(&component, |part| part.component);
        let at = match found {
            Ok(i) if parts[i].len == len => parts[i].at,
            _ => bytes.len(),
        };
        let part = Part { component, at, len };
        match found {
            Ok(i) => parts[i] = part,
            Err(i) => parts.insert(i, part),
        }
        bytes.resize(bytes.len().max(at + len), 0);
        let place = &mut bytes[at..at + len];
        place.fill(0);
        place
    }

    /// Set a component to bytes that were checked.
    pub(crate) fn put(&mut self, component: ComponentId, bytes: &[u8]) {
        self.place(component, bytes.len()).copy_from_slice(bytes);
    }

    /// Every component and its value, in ascending component order.
    pub fn components(&self) -> impl Iterator<Item = (ComponentId, &[u8])> + Clone {
        let Memory { parts, bytes } = &self.memory;
        parts
            .iter()
            .map(|part| (part.component, &bytes[part.at..part.at + part.len]))
    }

    /// Add a Rust-typed component by value.
    pub fn with<T: Component>(mut self, value: T) -> Self {
        let handle = T::handle();
        let place = self.place(handle.id, handle.stride);
        assert!(place.len() >= mem::size_of::<T>(), "stride below the size");
        // SAFETY: `value` is alive, `place` has room for it (checked above)
        // and is other memory.
        unsafe {
            ptr::copy_nonoverlapping(
                &value as *const T as *const u8,
                place.as_mut_ptr(),
                mem::size_of::<T>(),
            );
        }
        mem::forget(value);
        self
    }

    /// Add a component by raw bytes (scripting, serialization, etc.).
    ///
    /// The component must have an outside codec (registered, plain data, no
    /// padding, fields declared) and `bytes` must be exactly one value; otherwise the
    /// builder is not changed and the error says why.
    pub fn with_raw_bytes(
        mut self,
        component_id: ComponentId,
        bytes: impl AsRef<[u8]>,
    ) -> Result<Self, EntityBuilderError> {
        let codec = outside_codec(component_id).map_err(|e| match e {
            LayoutError::UnknownComponent { component } => {
                EntityBuilderError::ComponentNotRegistered {
                    component_id: component,
                }
            }
            other => other.into(),
        })?;
        let bytes = bytes.as_ref();
        if bytes.len() != codec.stride {
            return Err(EntityBuilderError::StrideMismatch {
                component_id,
                expected: codec.stride,
                actual: bytes.len(),
            });
        }
        self.put(component_id, bytes);
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::Key;
    use crate::{Position, Velocity};

    fn values(builder: &EntityBuilder) -> Vec<(ComponentId, Vec<u8>)> {
        let parts = builder.components();
        parts.map(|(id, bytes)| (id, bytes.to_vec())).collect()
    }

    #[test]
    fn components_are_in_order_and_the_last_value_counts() {
        let at = |x| Position { x, y: 0, z: 0 };
        let one = EntityBuilder::new()
            .with(at(1))
            .with(Key(5))
            .with(Velocity::new(3, 0, 0))
            .with(at(2));
        let other = EntityBuilder::new()
            .with(Velocity::new(3, 0, 0))
            .with(at(2))
            .with(Key(5));
        assert_eq!(values(&one), values(&other));
        assert_eq!(values(&one).len(), 3);
        assert!(values(&one).is_sorted_by(|a, b| a.0 < b.0));
        drop(one);
        assert!(values(&EntityBuilder::new()).is_empty());
    }

    #[test]
    fn all_spare_memory_has_room_for_the_largest_entity() {
        let mut pool = Pool {
            spare: Vec::new(),
            made: 0,
            room: (8, 128),
        };
        let (mut large, small) = (pool.take(), pool.take());
        large.bytes.resize(1_000, 1);
        large.parts.reserve_exact(20);
        pool.give_back(large);
        pool.give_back(small);
        assert_eq!(pool.spare.len(), pool.made);
        for memory in &pool.spare {
            assert!(memory.bytes.is_empty() && memory.parts.is_empty());
            assert!(memory.bytes.capacity() >= 1_000 && memory.parts.capacity() >= 20);
        }
        let made = pool.made;
        let all: Vec<_> = (0..made + 1).map(|_| pool.take()).collect();
        assert_eq!(pool.made, 2 * made);
        all.into_iter().for_each(|memory| pool.give_back(memory));
        assert_eq!(pool.spare.len(), pool.made);
    }
}
