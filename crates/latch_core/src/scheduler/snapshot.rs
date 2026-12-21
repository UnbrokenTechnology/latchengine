//! A saved simulation state.

use super::Key;
use super::SimError;
use crate::ecs::{
    outside_codec, raw_codec, ArchetypeLayout, Component, ComponentId, LayoutError, SavedLayout,
    World,
};
use std::collections::HashSet;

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
    /// The layout each column was saved with, checked on restore.
    pub layouts: Vec<SavedLayout>,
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
            let mut layouts = Vec::with_capacity(storage.columns().len());
            let mut columns = Vec::with_capacity(storage.columns().len());
            for column in storage.columns() {
                let id = column.plan().component_id;
                // Every stored component is registered; one without a raw
                // codec is saved with an empty hash and refused on restore.
                layouts.push(raw_codec(id).map(|c| c.saved()).unwrap_or(SavedLayout {
                    component: id,
                    stride: column.stride(),
                    align: 0,
                    hash: 0,
                }));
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
                layouts,
                columns,
            });
        }
        Self {
            tick,
            seed,
            archetypes,
        }
    }

    /// Check the whole snapshot against the current component registry,
    /// before a restore changes anything: each column's component has a
    /// raw codec whose size, alignment and layout hash match the saved
    /// ones, and holds exactly `rows` values. One registry lookup per
    /// column, none per entity.
    pub fn validate(&self) -> Result<(), LayoutError> {
        for image in &self.archetypes {
            let components = image.layout.components();
            if image.layouts.len() != components.len() || image.columns.len() != components.len() {
                return Err(LayoutError::BadLayout {
                    name: "snapshot".into(),
                    reason: format!(
                        "archetype of {} components has {} layouts and {} columns",
                        components.len(),
                        image.layouts.len(),
                        image.columns.len()
                    )
                    .into(),
                });
            }
            // A row count is only believable when some column pays bytes
            // for it; otherwise a forged count could allocate without end.
            if image.rows > 0 && !image.layouts.iter().any(|l| l.stride > 0) {
                return Err(LayoutError::BadLayout {
                    name: "snapshot".into(),
                    reason: format!("{} rows with no bytes", image.rows).into(),
                });
            }
            for ((&component, saved), bytes) in
                components.iter().zip(&image.layouts).zip(&image.columns)
            {
                let codec = raw_codec(component)?;
                codec.check_saved(saved)?;
                codec.check_column(image.rows, bytes)?;
            }
        }
        Ok(())
    }

    /// The snapshot as bytes, for a save file or the network.
    ///
    /// Format (all integers little-endian): magic `LTSN`, format version
    /// (u32), tick (u64), seed (u64), archetype count (u32); per archetype
    /// row count (u64), component count (u32); per component id (u32),
    /// stride (u32), alignment (u32), layout hash (u64), byte length
    /// (u64) and the column bytes.
    ///
    /// Refused if [`Snapshot::from_bytes`] could not read the result back:
    /// every stored component must declare its fields. So a game learns
    /// this when it first saves, not when a player loads.
    pub fn to_bytes(&self) -> Result<Vec<u8>, SimError> {
        self.validate_outside()?;
        let mut out = Vec::with_capacity(self.byte_len() + 64);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&self.tick.to_le_bytes());
        out.extend_from_slice(&self.seed.to_le_bytes());
        out.extend_from_slice(&(self.archetypes.len() as u32).to_le_bytes());
        for image in &self.archetypes {
            out.extend_from_slice(&(image.rows as u64).to_le_bytes());
            out.extend_from_slice(&(image.layouts.len() as u32).to_le_bytes());
            for (saved, bytes) in image.layouts.iter().zip(&image.columns) {
                out.extend_from_slice(&saved.component.to_le_bytes());
                out.extend_from_slice(&(saved.stride as u32).to_le_bytes());
                out.extend_from_slice(&(saved.align as u32).to_le_bytes());
                out.extend_from_slice(&saved.hash.to_le_bytes());
                out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
                out.extend_from_slice(bytes);
            }
        }
        Ok(out)
    }

    /// [`Snapshot::validate`] for bytes that leave or entered the process:
    /// fields must be declared, and every entity has a `Key` of its own.
    fn validate_outside(&self) -> Result<(), SimError> {
        self.validate()?;
        let mut keys = HashSet::with_capacity(self.entity_count());
        for image in &self.archetypes {
            for &component in image.layout.components() {
                outside_codec(component)?;
            }
            let column = image
                .layout
                .components()
                .iter()
                .position(|&c| c == Key::id())
                .ok_or_else(|| bad("entities without a key"))?;
            for key in image.columns[column].as_chunks::<8>().0 {
                let key = Key(u64::from_le_bytes(*key));
                if !keys.insert(key) {
                    return Err(SimError::DuplicateKey { key });
                }
            }
        }
        Ok(())
    }

    /// Read a snapshot written by [`Snapshot::to_bytes`] and check it with
    /// [`Snapshot::validate`]. Truncated or trailing bytes, an unknown
    /// format version, components out of order or repeated, entities with no
    /// key or the same one, and any column whose layout differs from the
    /// registered one are refused. Every component in the save must be
    /// registered first (a Rust type registers when its `id()` is used).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SimError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(bad("not a snapshot (magic)"));
        }
        let version = r.u32()?;
        if version != FORMAT_VERSION {
            return Err(bad(format!(
                "format version {version}, this build reads {FORMAT_VERSION}"
            )));
        }
        let tick = r.u64()?;
        let seed = r.u64()?;
        let count = r.u32()?;
        let mut archetypes = Vec::new();
        for _ in 0..count {
            let rows = usize::try_from(r.u64()?).map_err(|_| bad("row count too large"))?;
            let n = r.u32()? as usize;
            let mut ids: Vec<ComponentId> = Vec::new();
            let mut layouts = Vec::new();
            let mut columns = Vec::new();
            for _ in 0..n {
                let component = r.u32()?;
                if ids.last().is_some_and(|&last| last >= component) {
                    return Err(bad(format!(
                        "component {component} out of order or repeated"
                    )));
                }
                ids.push(component);
                let stride = r.u32()? as usize;
                let align = r.u32()? as usize;
                let hash = r.u64()?;
                let len = usize::try_from(r.u64()?).map_err(|_| bad("column too large"))?;
                layouts.push(SavedLayout {
                    component,
                    stride,
                    align,
                    hash,
                });
                columns.push(r.take(len)?.to_vec());
            }
            archetypes.push(ArchetypeImage {
                layout: ArchetypeLayout::new(ids),
                rows,
                strides: layouts.iter().map(|l| l.stride).collect(),
                layouts,
                columns,
            });
        }
        if r.at != bytes.len() {
            return Err(bad(format!("{} bytes after the end", bytes.len() - r.at)));
        }
        let snapshot = Self {
            tick,
            seed,
            archetypes,
        };
        snapshot.validate_outside()?;
        Ok(snapshot)
    }
}

const MAGIC: [u8; 4] = *b"LTSN";
/// Bump when the byte format above changes.
const FORMAT_VERSION: u32 = 1;

fn bad(reason: impl Into<String>) -> SimError {
    SimError::BadSnapshot {
        reason: reason.into(),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SimError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| {
                bad(format!(
                    "truncated: needs {n} bytes at offset {}, has {}",
                    self.at,
                    self.bytes.len() - self.at
                ))
            })?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, SimError> {
        let mut b = [0; 4];
        b.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Result<u64, SimError> {
        let mut b = [0; 8];
        b.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(b))
    }
}
