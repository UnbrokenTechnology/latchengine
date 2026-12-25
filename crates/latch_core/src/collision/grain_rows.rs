//! Solver rows in identity order, independent of which other components a
//! grain carries. Only the addresses change when a grain changes layout.

use super::grain_record::GrainRecord;
use super::{GrainComponents, ResolverError};
use crate::ecs::{ArchetypeId, Component, EntityId, World};
use crate::scheduler::Key;
use std::ops::Range;

#[derive(Default)]
pub(crate) struct GrainRows {
    pub layouts: Vec<(ArchetypeId, Range<usize>)>,
    /// The other buffer while they are looked up again.
    new_layouts: Vec<(ArchetypeId, Range<usize>)>,
    identities: Vec<(u64, EntityId)>,
    scratch: Vec<(u64, EntityId)>,
    /// (layout index, local row) for each solver row.
    pub sources: Vec<(u32, u32)>,
    pub slots: Vec<u32>,
}

impl GrainRows {
    /// Return whether a cached tick indexed by storage row still names
    /// the same grains. Check the identities even when no counts changed.
    pub fn refresh<G: GrainComponents>(&mut self, world: &World) -> Result<bool, ResolverError> {
        self.new_layouts.clear();
        self.scratch.clear();
        for &id in world.archetypes_with(G::Position::id()) {
            let Some(storage) = world.storage(id) else {
                continue;
            };
            if storage.is_empty() || storage.column(G::Velocity::id()).is_err() {
                continue;
            }
            let start = self.scratch.len();
            let rows = start + storage.entity_count();
            if rows > u32::MAX as usize {
                return Err(ResolverError::TooManyRows { rows });
            }
            self.new_layouts.push((id, start..rows));
            let ids = storage.entity_id_pages();
            if let Ok(column) = storage.column(Key::id()) {
                let keys = column.pages_read_typed::<Key>()?;
                for (keys, ids) in keys.pages().iter().zip(ids) {
                    self.scratch
                        .extend(keys.iter().zip(ids).map(|(key, &id)| (key.0, id)));
                }
            } else {
                for page in ids {
                    self.scratch
                        .extend(page.iter().map(|&id| (u64::from(id), id)));
                }
            }
        }
        if self.new_layouts == self.layouts && self.identities == self.scratch {
            return Ok(true);
        }
        std::mem::swap(&mut self.layouts, &mut self.new_layouts);
        std::mem::swap(&mut self.scratch, &mut self.identities);
        self.sources.clear();
        for (layout, (_, range)) in self.layouts.iter().enumerate() {
            self.sources
                .extend((0..range.len() as u32).map(|row| (layout as u32, row)));
        }
        // Entity ids break ties only in raw worlds with duplicate or
        // partially missing keys. Simulation keys are always unique.
        if !self.identities.is_sorted() {
            self.sources.sort_unstable_by_key(|&(layout, row)| {
                self.identities[self.layouts[layout as usize].1.start + row as usize]
            });
        }
        Ok(false)
    }

    /// Solver row `row`'s place among the rows of all layouts.
    pub fn storage_row(&self, row: usize) -> usize {
        let (layout, local) = self.sources[row];
        self.layouts[layout as usize].1.start + local as usize
    }

    pub fn key(&self, row: u32) -> u64 {
        self.identities[self.storage_row(row as usize)].0
    }

    /// Invert the spatial sort and the identity sort together for writeback.
    pub fn update_slots(&mut self, sorted: &[GrainRecord]) {
        self.slots.resize(sorted.len(), 0);
        for (slot, record) in sorted.iter().enumerate() {
            let index = self.storage_row(record.row as usize);
            self.slots[index] = slot as u32;
        }
    }
}
