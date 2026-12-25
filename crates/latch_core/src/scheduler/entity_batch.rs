//! Many entities as whole columns, for hand-overs and border copies.

use super::Key;
use crate::ecs::{ArchetypeLayout, Component};

/// The current values of a set of entities, one byte run per component and
/// archetype. What [`EntityRecord`](super::EntityRecord) is for one entity,
/// without an allocation per value: this is what servers exchange per tick.
#[derive(Clone, Debug, Default)]
pub struct EntityBatch {
    pub(super) tables: Vec<BatchTable>,
    /// Tables of earlier contents, for their memory: one per archetype.
    spare: Vec<BatchTable>,
}

impl PartialEq for EntityBatch {
    fn eq(&self, other: &Self) -> bool {
        self.tables == other.tables
    }
}
impl Eq for EntityBatch {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BatchTable {
    pub(super) layout: ArchetypeLayout,
    pub(super) rows: usize,
    /// One per component, in layout order.
    pub(super) columns: Vec<Vec<u8>>,
}

impl EntityBatch {
    /// Hold nothing, and keep the memory.
    pub fn clear(&mut self) {
        self.spare.append(&mut self.tables);
    }

    /// A table to fill, one column per component. Its columns still hold
    /// what they held before.
    pub(super) fn add_table(&mut self, layout: &ArchetypeLayout, rows: usize) -> &mut BatchTable {
        let used = self.spare.iter().position(|t| t.layout == *layout);
        let mut table = match used {
            Some(i) => self.spare.swap_remove(i),
            None => BatchTable {
                layout: layout.clone(),
                rows,
                columns: vec![Vec::new(); layout.components().len()],
            },
        };
        table.rows = rows;
        self.tables.push(table);
        self.tables.last_mut().expect("just added")
    }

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
