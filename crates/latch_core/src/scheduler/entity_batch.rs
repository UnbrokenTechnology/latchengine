//! Many entities as whole columns, for hand-overs and border copies.

use super::Key;
use crate::ecs::{ArchetypeLayout, Component};

/// The current values of a set of entities, one byte run per component and
/// archetype. What [`EntityRecord`](super::EntityRecord) is for one entity,
/// without an allocation per value: this is what servers exchange per tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntityBatch {
    pub(super) tables: Vec<BatchTable>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BatchTable {
    pub(super) layout: ArchetypeLayout,
    pub(super) rows: usize,
    /// One per component, in layout order.
    pub(super) columns: Vec<Vec<u8>>,
}

impl EntityBatch {
    pub fn len(&self) -> usize {
        self.tables.iter().map(|t| t.rows).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes of component data, keys included.
    pub fn byte_len(&self) -> usize {
        let columns = self.tables.iter().flat_map(|t| &t.columns);
        columns.map(Vec::len).sum()
    }

    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.tables.iter().flat_map(BatchTable::keys)
    }
}

impl BatchTable {
    pub(super) fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        let components = self.layout.components();
        let index = components.iter().position(|&c| c == Key::id());
        let bytes = index.map_or(&[][..], |i| self.columns[i].as_slice());
        let keys = bytes.as_chunks::<8>().0.iter();
        keys.map(|raw| Key(u64::from_le_bytes(*raw)))
    }
}
