//! A saved simulation state.

use crate::ecs::{ArchetypeLayout, World};

/// The whole owned state of a simulation at a tick boundary: tick number,
/// seed and the current value of every component of every owned entity,
/// archetype by archetype in storage row order.
///
/// Restoring rebuilds the same rows in the same order, so a system that
/// (wrongly) depends on row order still replays exactly; systems written
/// for the scheduler do not depend on it. Border copies are not included:
/// they belong to other servers and are sent again each tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub(crate) tick: u64,
    pub(crate) seed: u64,
    pub(crate) archetypes: Vec<ArchetypeImage>,
}

/// One archetype: its layout, row count, and each column's current buffer
/// as one byte run (`rows * stride` bytes, rows in storage order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArchetypeImage {
    pub layout: ArchetypeLayout,
    pub rows: usize,
    pub strides: Vec<usize>,
    pub columns: Vec<Vec<u8>>,
}

impl Snapshot {
    /// The tick this state is the start of.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn entity_count(&self) -> usize {
        self.archetypes.iter().map(|a| a.rows).sum()
    }

    /// Bytes of component data held.
    pub fn byte_len(&self) -> usize {
        self.archetypes
            .iter()
            .flat_map(|a| a.columns.iter())
            .map(Vec::len)
            .sum()
    }

    pub(crate) fn capture(world: &World, tick: u64, seed: u64) -> Self {
        let mut archetypes = Vec::new();
        for (_, storage) in world.archetypes() {
            if storage.is_empty() {
                continue;
            }
            let mut strides = Vec::with_capacity(storage.columns().len());
            let mut columns = Vec::with_capacity(storage.columns().len());
            for column in storage.columns() {
                let mut bytes = Vec::with_capacity(column.len() * column.stride());
                for page in 0..column.page_count() {
                    if let Ok(run) = column.slice_read(column.page_range(page)) {
                        bytes.extend_from_slice(run);
                    }
                }
                strides.push(column.stride());
                columns.push(bytes);
            }
            archetypes.push(ArchetypeImage {
                layout: storage.plan().layout.clone(),
                rows: storage.entity_count(),
                strides,
                columns,
            });
        }
        Self {
            tick,
            seed,
            archetypes,
        }
    }
}
