//! Entities that come and go: what systems asked for during a tick, applied
//! at its end, and what a game added between ticks, for running them again.

use super::Key;
use crate::ecs::{ComponentId, Part};
use std::ops::Range;

/// Structural changes recorded during a tick and applied at its end.
#[derive(Default)]
pub(crate) struct Commands {
    pub despawns: Vec<Key>,
    pub spawns: SpawnList,
}

impl Commands {
    /// Hold nothing, and keep the memory.
    pub fn clear(&mut self) {
        self.despawns.clear();
        self.spawns.clear();
    }

    /// Into key order: the order in which threads recorded them cannot
    /// matter. Two of one kind for one entity do the same, or are refused.
    pub fn sort(&mut self) {
        self.despawns.sort_unstable();
        self.spawns.entities.sort_unstable_by_key(|e| e.key);
    }
}

/// New entities, their values one after another in one memory.
#[derive(Default)]
pub(crate) struct SpawnList {
    entities: Vec<NewEntity>,
    parts: Vec<Part>,
    bytes: Vec<u8>,
}

struct NewEntity {
    key: Key,
    parts: Range<usize>,
}

impl SpawnList {
    /// `parts` are the entity's components, its key among them, ascending.
    pub fn push<'a>(&mut self, key: Key, parts: impl Iterator<Item = (ComponentId, &'a [u8])>) {
        let first = self.parts.len();
        for (component, bytes) in parts {
            let (at, len) = (self.bytes.len(), bytes.len());
            self.parts.push(Part { component, at, len });
            self.bytes.extend_from_slice(bytes);
        }
        let parts = first..self.parts.len();
        self.entities.push(NewEntity { key, parts });
    }

    pub fn iter(
        &self,
        entities: Range<usize>,
    ) -> impl Iterator<Item = (Key, impl Iterator<Item = (ComponentId, &[u8])> + Clone)> {
        self.entities[entities].iter().map(|entity| {
            let parts = self.parts[entity.parts.clone()].iter();
            let value = |part: &Part| (part.component, &self.bytes[part.at..part.at + part.len]);
            (entity.key, parts.map(value))
        })
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn clear(&mut self) {
        self.entities.clear();
        self.parts.clear();
        self.bytes.clear();
    }

    /// Forget the first `count` entities. For a list that was not sorted.
    fn drop_first(&mut self, count: usize) {
        let kept = self.entities.get(count);
        let part = kept.map_or(self.parts.len(), |entity| entity.parts.start);
        let byte = self.parts.get(part).map_or(self.bytes.len(), |p| p.at);
        self.entities.drain(..count);
        self.parts.drain(..part);
        self.bytes.drain(..byte);
        for entity in &mut self.entities {
            entity.parts = entity.parts.start - part..entity.parts.end - part;
        }
        self.parts.iter_mut().for_each(|p| p.at -= byte);
    }
}

/// Entities added between ticks, by the tick they were added before.
#[derive(Default)]
pub(crate) struct SpawnLog {
    list: SpawnList,
    /// One per entity, ascending.
    ticks: Vec<u64>,
    /// So many at the front are of ticks nobody asks for any more.
    gone: usize,
}

impl SpawnLog {
    /// `tick` is not before the one of the last entity.
    pub fn push<'a>(
        &mut self,
        tick: u64,
        key: Key,
        parts: impl Iterator<Item = (ComponentId, &'a [u8])>,
    ) {
        debug_assert!(self.ticks.last().is_none_or(|&last| last <= tick));
        self.list.push(key, parts);
        self.ticks.push(tick);
    }

    /// The entities added before `tick`, in the order they were added.
    pub fn at(
        &self,
        tick: u64,
    ) -> impl Iterator<Item = (Key, impl Iterator<Item = (ComponentId, &[u8])> + Clone)> {
        let from = self.ticks.partition_point(|&t| t < tick);
        let to = self.ticks.partition_point(|&t| t <= tick);
        self.list.iter(from..to)
    }

    pub fn drop_before(&mut self, tick: u64) {
        self.gone = self.ticks.partition_point(|&t| t < tick);
        // Moving the rest down costs less than what was added since.
        if self.gone > 0 && self.gone * 2 >= self.ticks.len() {
            self.list.drop_first(self.gone);
            self.ticks.drain(..self.gone);
            self.gone = 0;
        }
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.ticks.clear();
        self.gone = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_gives_back_what_each_tick_added() {
        let mut log = SpawnLog::default();
        let added = |tick: u64| (0..tick % 4).map(move |i| Key(tick * 10 + i));
        let value = |key: Key| [key.0 as u8; 5];
        for tick in 0..100u64 {
            for key in added(tick) {
                let value = value(key);
                let parts = [(1, &value[..2]), (7, &value[..0]), (9, &value[..])];
                // Entities have different numbers of components.
                log.push(tick, key, parts.into_iter().skip((key.0 % 3) as usize));
            }
            log.drop_before(tick.saturating_sub(16));
            assert!(log.ticks.len() < 60, "old ones stay");
            for past in tick.saturating_sub(16)..=tick + 1 {
                let there = if past > tick { 0..0 } else { 0..past % 4 };
                let mut found = log.at(past);
                for i in there {
                    let added = Key(past * 10 + i);
                    let value = value(added);
                    let all = [(1, &value[..2]), (7, &value[..0]), (9, &value[..])];
                    let (key, parts) = found.next().unwrap();
                    assert_eq!(key, added);
                    let parts: Vec<_> = parts.map(|(id, bytes)| (id, bytes.to_vec())).collect();
                    let all = all.into_iter().skip((key.0 % 3) as usize);
                    let all: Vec<_> = all.map(|(id, bytes)| (id, bytes.to_vec())).collect();
                    assert_eq!(parts, all);
                }
                assert!(found.next().is_none());
            }
        }
    }
}
