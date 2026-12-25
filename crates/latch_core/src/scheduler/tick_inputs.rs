//! The inputs of one tick.

use super::Key;
use crate::ecs::{outside_codec, Component, ComponentId, LayoutError};
use std::{mem, ptr, slice};

/// Component values to set on entities at the start of a tick, before any
/// system runs: player commands and anything else from outside the
/// simulation. With the previous state, they are all a tick depends on.
///
/// Kept sorted by (key, component), so the order in which they arrived does
/// not matter; setting the same pair twice keeps the last value. A
/// simulation applies the inputs of the entities it owns and ignores the
/// rest, so every server can be given the same inputs.
///
/// `clear` keeps the memory, so one that is used again asks for none.
#[derive(Clone, Debug, Default)]
pub struct TickInputs {
    /// Sorted runs one after another, none of them empty. Short, so that an
    /// input in the middle moves few others however many there are.
    runs: Vec<Vec<Entry>>,
    /// Emptied runs.
    spare: Vec<Vec<Entry>>,
    /// The values, in the order they came.
    bytes: Vec<u8>,
}

const LONGEST_RUN: usize = 256;

#[derive(Clone, Copy, Debug)]
struct Entry {
    id: (Key, ComponentId),
    start: u32,
    len: u32,
}

impl Entry {
    fn range(&self) -> std::ops::Range<usize> {
        self.start as usize..self.start as usize + self.len as usize
    }
}

impl PartialEq for TickInputs {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}
impl Eq for TickInputs {}

impl TickInputs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set component `T` of entity `key` to `value` (a plain-data type).
    pub fn set<T: Component + Copy>(&mut self, key: Key, value: T) {
        self.insert((key, T::id()), Self::bytes(&value));
    }

    /// Resolve a fallback only when an explicit command did not claim this slot.
    pub fn set_if_absent<T: Component + Copy>(&mut self, key: Key, produce: impl FnOnce() -> T) {
        if !self.contains::<T>(key) {
            self.set(key, produce());
        }
    }

    /// Hold nothing, and keep the memory.
    pub fn clear(&mut self) {
        self.runs.iter_mut().for_each(Vec::clear);
        self.spare.append(&mut self.runs);
        self.bytes.clear();
    }

    /// The run `id` belongs in, and its place there.
    fn find(&self, id: (Key, ComponentId)) -> (usize, Result<usize, usize>) {
        let after = self.runs.partition_point(|run| run[0].id <= id);
        let run = after.saturating_sub(1);
        let place = self.runs.get(run).map_or(Err(0), |entries| {
            entries.binary_search_by_key(&id, |entry| entry.id)
        });
        (run, place)
    }

    fn insert(&mut self, id: (Key, ComponentId), value: &[u8]) {
        let (mut run, place) = self.find(id);
        if let Ok(at) = place {
            let old = self.runs[run][at];
            if old.len as usize == value.len() {
                self.bytes[old.range()].copy_from_slice(value);
                return;
            }
        }
        let start = u32::try_from(self.bytes.len()).expect("under 4 GiB of inputs a tick");
        self.bytes.extend_from_slice(value);
        let entry = Entry {
            id,
            start,
            len: value.len() as u32,
        };
        let mut at = match place {
            Ok(at) => {
                self.runs[run][at] = entry;
                return;
            }
            Err(at) => at,
        };
        if self.runs.get(run).is_none_or(|r| r.len() == LONGEST_RUN) {
            let mut new = self.spare.pop().unwrap_or_default();
            if run + 1 >= self.runs.len() && at == self.runs.get(run).map_or(0, Vec::len) {
                // Inputs mostly come in order: leave the full runs full.
                run = self.runs.len();
                at = 0;
                self.runs.push(new);
            } else {
                new.extend(self.runs[run].drain(LONGEST_RUN / 2..));
                self.runs.insert(run + 1, new);
                if at > LONGEST_RUN / 2 {
                    run += 1;
                    at -= LONGEST_RUN / 2;
                }
            }
        }
        self.runs[run].insert(at, entry);
    }

    fn bytes<T: Component + Copy>(value: &T) -> &[u8] {
        debug_assert!(
            crate::ecs::with_meta(T::id(), crate::ecs::padding_bytes) == Some(0),
            "input component {} has padding",
            T::NAME
        );
        // SAFETY: `value` is a live `T` of `size_of::<T>()` bytes,
        // borrowed for the slice's whole life. Reading them as `u8` is
        // defined only if `T` has no padding (padding is uninitialised).
        // `T: Copy` rules out owned resources; padding is checked above
        // in debug builds against declared fields, and an input type
        // must declare none (see `ecs::layout`).
        unsafe { slice::from_raw_parts(ptr::from_ref(value).cast::<u8>(), mem::size_of::<T>()) }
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
        self.insert((key, component), bytes);
        Ok(())
    }

    /// Add every input of `later`; for the same entity and component the
    /// value of `later` counts.
    pub fn merge(&mut self, later: &TickInputs) {
        for (key, component, bytes) in later.iter() {
            self.insert((key, component), bytes);
        }
    }

    /// Add the inputs `from` has for the entity `key`.
    pub fn merge_entity(&mut self, from: &TickInputs, key: Key) {
        let (run, place) = from.find((key, 0));
        let at = place.unwrap_or_else(|at| at);
        let entries = from.runs.iter().skip(run).flatten().skip(at);
        for entry in entries.take_while(|entry| entry.id.0 == key) {
            self.insert(entry.id, &from.bytes[entry.range()]);
        }
    }

    /// Add the inputs of `other` for which there is no value here.
    pub(crate) fn merge_missing(&mut self, other: &TickInputs) {
        for (key, component, bytes) in other.iter() {
            if self.find((key, component)).1.is_err() {
                self.insert((key, component), bytes);
            }
        }
    }

    /// Drop the inputs of every other entity.
    pub(crate) fn keep_only(&mut self, keep: impl Fn(Key) -> bool) {
        for run in &mut self.runs {
            run.retain(|entry| keep(entry.id.0));
        }
        let spare = &mut self.spare;
        self.runs.retain_mut(|run| {
            if run.is_empty() {
                spare.push(std::mem::take(run));
                return false;
            }
            true
        });
    }

    /// Every entity with an input, in key order.
    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        let mut last = None;
        let keys = self.runs.iter().flatten().map(|entry| entry.id.0);
        keys.filter(move |&key| last.replace(key) != Some(key))
    }

    pub fn contains<T: Component>(&self, key: Key) -> bool {
        self.find((key, T::id())).1.is_ok()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.runs.iter().map(Vec::len).sum()
    }

    /// Every input in (key, component) order.
    pub fn iter(&self) -> impl Iterator<Item = (Key, ComponentId, &[u8])> {
        let entries = self.runs.iter().flatten();
        entries.map(|entry| (entry.id.0, entry.id.1, &self.bytes[entry.range()]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Against a plain sorted map, in and out of order, with values set
    /// twice, and again in the memory of the round before.
    #[test]
    fn inputs_are_sorted_and_the_last_value_counts() {
        let mut inputs = TickInputs::new();
        let mut state = 1u64;
        for (round, count) in [3, 5_000, 700, 0, 5_000].into_iter().enumerate() {
            inputs.clear();
            let mut expected = BTreeMap::new();
            for i in 0..count {
                state = state.wrapping_mul(6_364_136_223_846_793_005) + 1;
                let key = if round == 2 { i } else { state >> 52 };
                let id = (Key(key), (state >> 40) as ComponentId % 3);
                let value = state.to_le_bytes();
                inputs.insert(id, &value[..4]);
                expected.insert(id, value[..4].to_vec());
            }
            let same = |inputs: &TickInputs, expected: &BTreeMap<(Key, ComponentId), Vec<u8>>| {
                assert_eq!(inputs.len(), expected.len());
                let expected = expected.iter().map(|(id, v)| (id.0, id.1, &v[..]));
                assert!(inputs.iter().eq(expected));
            };
            same(&inputs, &expected);
            assert!(inputs
                .runs
                .iter()
                .all(|r| (1..=LONGEST_RUN).contains(&r.len())));

            let mut one = TickInputs::new();
            let mut merged = TickInputs::new();
            for key in expected.keys().map(|id| id.0).step_by(7) {
                one.merge_entity(&inputs, key);
            }
            let picked: Vec<Key> = expected.keys().map(|id| id.0).step_by(7).collect();
            expected.retain(|id, _| picked.contains(&id.0));
            same(&one, &expected);
            merged.merge_missing(&one);
            merged.merge(&one);
            assert_eq!(merged, one);
            inputs.keep_only(|key| picked.contains(&key));
            assert_eq!(inputs, one);
        }
    }
}
