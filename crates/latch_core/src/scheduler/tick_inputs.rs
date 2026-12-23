//! The inputs of one tick.

use super::Key;
use crate::ecs::{outside_codec, Component, ComponentId, LayoutError};
use std::collections::BTreeMap;
use std::{mem, ptr, slice};

/// Component values to set on entities at the start of a tick, before any
/// system runs: player commands and anything else from outside the
/// simulation. With the previous state, they are all a tick depends on.
///
/// Kept sorted by (key, component), so the order in which they arrived does
/// not matter; setting the same pair twice keeps the last value. A
/// simulation applies the inputs of the entities it owns and ignores the
/// rest, so every server can be given the same inputs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickInputs {
    values: BTreeMap<(Key, ComponentId), Box<[u8]>>,
}

impl TickInputs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set component `T` of entity `key` to `value` (a plain-data type).
    pub fn set<T: Component + Copy>(&mut self, key: Key, value: T) {
        self.values.insert((key, T::id()), Self::bytes(value));
    }

    /// Resolve a fallback only when an explicit command did not claim this slot.
    pub fn set_if_absent<T: Component + Copy>(&mut self, key: Key, produce: impl FnOnce() -> T) {
        self.values
            .entry((key, T::id()))
            .or_insert_with(|| Self::bytes(produce()));
    }

    fn bytes<T: Component + Copy>(value: T) -> Box<[u8]> {
        debug_assert!(
            crate::ecs::padding_bytes(&crate::ecs::meta_of(T::id()).expect("registered")) == 0,
            "input component {} has padding",
            T::NAME
        );
        let bytes = {
            // SAFETY: `value` is a live `T` of `size_of::<T>()` bytes,
            // borrowed for the slice's whole life. Reading them as `u8` is
            // defined only if `T` has no padding (padding is uninitialised).
            // `T: Copy` rules out owned resources; padding is checked below
            // in debug builds against declared fields, and an input type
            // must declare none (see `ecs::layout`).
            unsafe {
                slice::from_raw_parts(ptr::from_ref(&value).cast::<u8>(), mem::size_of::<T>())
            }
        };
        bytes.into()
    }

    /// Set a component by id from raw bytes (scripts, network).
    ///
    /// Refused, leaving the inputs unchanged, unless the component has an
    /// outside codec (registered, plain data, no padding, fields declared)
    /// and `bytes` is exactly one value of it. Costs one registry lookup per call; the tick then
    /// copies the bytes without further checks.
    pub fn set_raw(
        &mut self,
        key: Key,
        component: ComponentId,
        bytes: &[u8],
    ) -> Result<(), LayoutError> {
        outside_codec(component)?.check_value(bytes)?;
        self.values.insert((key, component), bytes.into());
        Ok(())
    }

    /// Add every input of `later`; for the same entity and component the
    /// value of `later` counts.
    pub fn merge(&mut self, later: &TickInputs) {
        let values = later.values.iter();
        self.values.extend(values.map(|(k, v)| (*k, v.clone())));
    }

    /// Add the inputs `from` has for the entity `key`.
    pub fn merge_entity(&mut self, from: &TickInputs, key: Key) {
        let of_key = from.values.range((key, 0)..=(key, ComponentId::MAX));
        self.values.extend(of_key.map(|(k, v)| (*k, v.clone())));
    }

    /// Add the inputs of `other` for which there is no value here.
    pub(crate) fn merge_missing(&mut self, other: &TickInputs) {
        for (k, v) in &other.values {
            self.values.entry(*k).or_insert_with(|| v.clone());
        }
    }

    /// Drop the inputs of every other entity.
    pub(crate) fn keep_only(&mut self, keep: impl Fn(Key) -> bool) {
        self.values.retain(|(key, _), _| keep(*key));
    }

    /// Every entity with an input, in key order.
    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        let mut last = None;
        let keys = self.values.keys().map(|&(key, _)| key);
        keys.filter(move |&key| last.replace(key) != Some(key))
    }

    pub fn contains<T: Component>(&self, key: Key) -> bool {
        self.values.contains_key(&(key, T::id()))
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Every input in (key, component) order.
    pub fn iter(&self) -> impl Iterator<Item = (Key, ComponentId, &[u8])> {
        self.values
            .iter()
            .map(|(&(key, component), bytes)| (key, component, &bytes[..]))
    }
}
