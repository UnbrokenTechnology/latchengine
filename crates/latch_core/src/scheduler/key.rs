//! Stable entity identity.

use crate::define_component;

/// Component id reserved for [`Key`]. Fixed so that saved snapshots and
/// state hashes mean the same in every process.
pub const KEY_COMPONENT_ID: u32 = 0x7FFF_0000;

/// The stable identity of an entity in a [`Simulation`](super::Simulation).
///
/// `Entity` is a local handle: its index is a storage slot, so it depends on
/// creation order and slot reuse, and it changes when another server takes
/// the entity over. A `Key` never changes. Systems refer to other entities
/// by key, state hashes and snapshots are by key, and hand-overs keep it.
///
/// Every simulated entity has exactly one `Key`, set when it is spawned.
/// Systems cannot declare a write to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Key(pub u64);
define_component!(Key { 0 }, KEY_COMPONENT_ID, "latch.Key");

impl Key {
    /// The key of the `n`-th entity that `parent` spawns in `tick`.
    ///
    /// Derived from data the spawning system already has, not from a
    /// counter on the server, so the same entity gets the same key whichever
    /// server (or how many servers) ran the tick. Two different inputs give
    /// the same key with a chance of about 2^-64 per pair; `Simulation`
    /// reports such a collision as an error rather than merging entities.
    #[inline]
    pub fn derive(parent: Key, tick: u64, n: u64) -> Key {
        let mut h = mix(parent.0 ^ 0x6C61_7463_685F_6B65);
        h = mix(h ^ tick);
        Key(mix(h ^ n))
    }
}

/// SplitMix64 finalizer: a bijection on `u64` with good avalanche.
#[inline]
pub(crate) fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
