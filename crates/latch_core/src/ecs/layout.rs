//! Layout checks for component bytes that cross a boundary.
//!
//! Component values enter the simulation as raw bytes from scripts, the
//! network (tick inputs, hand-overs, border copies) and saves. Storage
//! copies those bytes into columns as they are, so every such boundary
//! checks the bytes against the registered layout first, once per value or
//! column, and refuses a mismatch with a [`LayoutError`] before it changes
//! any state. Border copies are checked per value every tick, so that path
//! ([`check_values`]) does not compute the layout hash.
//!
//! The codec of a component is its registered layout: size, alignment,
//! stride, field table and the [`layout_hash`] over all of them. A
//! component may cross a raw boundary only when that codec says every byte
//! is data: plain data (`pod`) and no padding (stride equals size, and
//! declared fields, if any, cover every byte). Padding bytes have no defined
//! value, so bytes received for them could not be stored or hashed
//! deterministically.
//!
//! There are two strengths. Bytes that never left the process (rollback
//! snapshots, hand-overs, border copies) need [`raw_codec`]. Bytes from
//! outside (raw tick inputs, `with_raw_bytes`, saved files) need
//! [`outside_codec`], which also requires declared fields: without them
//! neither padding nor two swapped fields of one size could be noticed.
//!
//! # When a component changes
//!
//! Adding, removing, moving or renaming a field changes the layout hash, so
//! older saves are refused. To keep reading them, give the new layout a new
//! name (and id, if explicit), keep the old type under the old name, load
//! the save and replace the old component entity by entity. See
//! `docs/system-scheduler.md`, "When a component changes".

use super::component::{with_meta, ComponentId, ComponentMeta, FieldMeta};
use thiserror::Error;

/// Why component bytes, a component layout or a saved column were refused.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum LayoutError {
    #[error("component {component} is not registered")]
    UnknownComponent { component: ComponentId },
    #[error("component '{name}' ({component}) owns resources, so raw bytes cannot carry it")]
    NotPlainData {
        component: ComponentId,
        name: Box<str>,
    },
    #[error("component '{name}' ({component}) has {padding} padding bytes (size {size}, stride {stride}); raw bytes cannot carry it")]
    HasPadding {
        component: ComponentId,
        name: Box<str>,
        size: usize,
        stride: usize,
        padding: usize,
    },
    #[error("component '{name}' ({component}) does not declare its fields, so bytes from outside cannot be checked; list them: define_component!(Type {{ a, b }}, \"{name}\")")]
    FieldsNotDeclared {
        component: ComponentId,
        name: Box<str>,
    },
    #[error("component {component} takes {expected} bytes, got {got}")]
    WrongSize {
        component: ComponentId,
        expected: usize,
        got: usize,
    },
    #[error("column of component {component} holds {got} bytes, expected {rows} rows of {stride} = {expected}")]
    Truncated {
        component: ComponentId,
        rows: usize,
        stride: usize,
        expected: usize,
        got: usize,
    },
    #[error("component {component} was saved with alignment {saved}, it now has {current}")]
    WrongAlignment {
        component: ComponentId,
        saved: usize,
        current: usize,
    },
    #[error("component {component} was saved with layout {saved:#018x}, it now has {current:#018x} (fields, size or stride changed)")]
    LayoutChanged {
        component: ComponentId,
        saved: u64,
        current: u64,
    },
    #[error("expected component {expected} at this place, got {got}")]
    WrongComponent {
        expected: ComponentId,
        got: ComponentId,
    },
    #[error("component {component} appears twice")]
    Duplicate { component: ComponentId },
    #[error("bad layout for '{name}': {reason}")]
    BadLayout { name: Box<str>, reason: Box<str> },
}

/// Stable fingerprint of a component layout: FNV-1a (64 bit) over id, name,
/// size, alignment, stride, `pod` and every field, in little-endian. The
/// same layout gives the same value on every platform; any change of a
/// field's name, offset or size changes it. Computed once per column or
/// input value at a boundary, never for border copies.
pub fn layout_hash(meta: &ComponentMeta) -> u64 {
    let mut h = Fnv64::new();
    h.u64(u64::from(meta.id));
    h.str(&meta.name);
    h.u64(meta.size as u64);
    h.u64(meta.align as u64);
    h.u64(meta.stride as u64);
    h.u64(u64::from(meta.pod));
    h.u64(meta.fields.len() as u64);
    for field in meta.fields.iter() {
        h.str(&field.name);
        h.u64(field.offset as u64);
        h.u64(field.size as u64);
    }
    h.0
}

struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u64(s.len() as u64);
        self.bytes(s.as_bytes());
    }
}

/// Check that a layout is well formed: alignment a power of two, stride a
/// multiple of it and at least the size, every field inside the value and
/// no two fields overlapping. Run at registration.
pub(crate) fn check_layout(meta: &ComponentMeta) -> Result<(), LayoutError> {
    let bad = |reason: String| LayoutError::BadLayout {
        name: meta.name.clone(),
        reason: reason.into(),
    };
    if !meta.align.is_power_of_two() {
        return Err(bad("component alignment must be power-of-two".into()));
    }
    if meta.stride < meta.size {
        return Err(bad("stride must be >= size".into()));
    }
    if !meta.stride.is_multiple_of(meta.align) {
        return Err(bad("stride must be a multiple of alignment".into()));
    }
    let mut fields: Vec<&FieldMeta> = meta.fields.iter().collect();
    fields.sort_by_key(|f| f.offset);
    let mut end = 0;
    for field in fields {
        let field_end = field.offset.checked_add(field.size);
        if field_end.is_none_or(|e| e > meta.size) {
            return Err(bad(format!(
                "field '{}' ({} bytes at {}) runs past the value's {} bytes",
                field.name, field.size, field.offset, meta.size
            )));
        }
        if field.offset < end {
            return Err(bad(format!(
                "field '{}' overlaps the one before it",
                field.name
            )));
        }
        end = field.offset + field.size;
    }
    Ok(())
}

/// Bytes of a value that hold no data: stride beyond size, plus, when
/// fields are declared, the bytes no field covers. A Rust type that
/// declares no fields is taken at its size (`size_of` cannot see padding
/// inside it); declare its fields to have them checked.
pub fn padding_bytes(meta: &ComponentMeta) -> usize {
    let tail = meta.stride - meta.size;
    if meta.fields.is_empty() {
        return tail;
    }
    let covered: usize = meta.fields.iter().map(|f| f.size).sum();
    tail + meta.size.saturating_sub(covered)
}

/// The codec of `component` for raw bytes: its layout, if raw bytes may
/// carry it (registered, plain data, no padding).
pub fn raw_codec(component: ComponentId) -> Result<RawCodec, LayoutError> {
    with_meta(component, |meta| {
        if !meta.pod {
            return Err(LayoutError::NotPlainData {
                component,
                name: meta.name.clone(),
            });
        }
        let padding = padding_bytes(meta);
        if padding != 0 {
            return Err(LayoutError::HasPadding {
                component,
                name: meta.name.clone(),
                size: meta.size,
                stride: meta.stride,
                padding,
            });
        }
        Ok(RawCodec {
            component,
            stride: meta.stride,
            align: meta.align,
            hash: layout_hash(meta),
        })
    })
    .unwrap_or(Err(LayoutError::UnknownComponent { component }))
}

/// The codec of `component` for bytes from outside the process: a
/// [`raw_codec`] whose fields are declared (a component of size 0 has none).
pub fn outside_codec(component: ComponentId) -> Result<RawCodec, LayoutError> {
    let codec = raw_codec(component)?;
    with_meta(component, |meta| {
        if meta.fields.is_empty() && meta.size != 0 {
            return Err(LayoutError::FieldsNotDeclared {
                component,
                name: meta.name.clone(),
            });
        }
        Ok(codec)
    })
    .unwrap_or(Err(LayoutError::UnknownComponent { component }))
}

/// The checked layout of one component for raw bytes, looked up once and
/// then used for any number of values or rows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RawCodec {
    pub component: ComponentId,
    /// Bytes per value (equal to the size: a codec has no padding).
    pub stride: usize,
    pub align: usize,
    pub hash: u64,
}

impl RawCodec {
    /// Check the bytes of one value.
    pub fn check_value(&self, bytes: &[u8]) -> Result<(), LayoutError> {
        if bytes.len() != self.stride {
            return Err(LayoutError::WrongSize {
                component: self.component,
                expected: self.stride,
                got: bytes.len(),
            });
        }
        Ok(())
    }

    /// Check a column of `rows` values.
    pub fn check_column(&self, rows: usize, bytes: &[u8]) -> Result<(), LayoutError> {
        let expected = rows.checked_mul(self.stride);
        if expected != Some(bytes.len()) {
            return Err(LayoutError::Truncated {
                component: self.component,
                rows,
                stride: self.stride,
                expected: expected.unwrap_or(usize::MAX),
                got: bytes.len(),
            });
        }
        Ok(())
    }

    /// Check that a saved layout is this one.
    pub fn check_saved(&self, saved: &SavedLayout) -> Result<(), LayoutError> {
        if saved.component != self.component {
            return Err(LayoutError::WrongComponent {
                expected: self.component,
                got: saved.component,
            });
        }
        if saved.stride != self.stride {
            return Err(LayoutError::WrongSize {
                component: self.component,
                expected: self.stride,
                got: saved.stride,
            });
        }
        if saved.align != self.align {
            return Err(LayoutError::WrongAlignment {
                component: self.component,
                saved: saved.align,
                current: self.align,
            });
        }
        if saved.hash != self.hash {
            return Err(LayoutError::LayoutChanged {
                component: self.component,
                saved: saved.hash,
                current: self.hash,
            });
        }
        Ok(())
    }

    pub fn saved(&self) -> SavedLayout {
        SavedLayout {
            component: self.component,
            stride: self.stride,
            align: self.align,
            hash: self.hash,
        }
    }
}

/// The layout a column was saved with, kept next to its bytes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SavedLayout {
    pub component: ComponentId,
    pub stride: usize,
    pub align: usize,
    pub hash: u64,
}

/// Check one entity's components (in any order, one slice per id) for
/// raw entry: each id once, each with a raw codec and the right size.
pub fn check_values<'a>(
    parts: impl IntoIterator<Item = (ComponentId, &'a [u8])>,
) -> Result<(), LayoutError> {
    let mut seen: Vec<ComponentId> = Vec::new();
    for (component, bytes) in parts {
        if seen.contains(&component) {
            return Err(LayoutError::Duplicate { component });
        }
        seen.push(component);
        // Border copies come through here every tick, and hashing the layout
        // would cost more than the copy. Only a refusal needs the full codec.
        let fits = with_meta(component, |meta| {
            meta.pod && padding_bytes(meta) == 0 && meta.stride == bytes.len()
        });
        if fits != Some(true) {
            raw_codec(component)?.check_value(bytes)?;
        }
    }
    Ok(())
}
