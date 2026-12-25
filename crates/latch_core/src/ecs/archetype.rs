//! Archetype identification helpers.
//!
//! Archetypes group entities that share an identical set of component
//! types. We compute a stable 64-bit identifier by hashing the sorted
//! component IDs with a hash the engine owns (FNV-1a), so the same set
//! gets the same id in every process, build and platform. This allows
//! cheap equality checks, use as map keys, and saving or sending ids.

use crate::ecs::ComponentId;

pub type ArchetypeId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchetypeLayout {
    id: ArchetypeId,
    components: Box<[ComponentId]>,
}

impl ArchetypeLayout {
    pub fn new(mut components: Vec<ComponentId>) -> Self {
        components.sort_unstable();
        components.dedup();
        let id = archetype_id(components.iter().copied());
        Self {
            id,
            components: components.into_boxed_slice(),
        }
    }

    #[inline]
    pub fn id(&self) -> ArchetypeId {
        self.id
    }

    #[inline]
    pub fn components(&self) -> &[ComponentId] {
        &self.components
    }

    #[inline]
    pub fn contains(&self, id: ComponentId) -> bool {
        self.components.binary_search(&id).is_ok()
    }
}

/// FNV-1a 64 over the component ids as little-endian `u32` bytes.
///
/// `std`'s `DefaultHasher` is not promised to stay the same between Rust
/// releases, so it cannot be used for ids that are saved or sent.
///
/// `components` are ascending, each once.
pub(crate) fn archetype_id(components: impl Iterator<Item = ComponentId>) -> ArchetypeId {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    components
        .flat_map(|c| c.to_le_bytes())
        .fold(FNV_OFFSET_BASIS, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
        })
}
