//! Order-free hash of a world's state.

use super::key::mix;
use super::Key;
use crate::ecs::{Component, World};

/// Sum over entities of a hash of (component id, value bytes) for each of
/// its components. The sum does not depend on row, archetype or page
/// order, so two worlds holding the same entities by key hash the same
/// however they were built; the union of disjoint worlds hashes to the sum
/// of their hashes. Components must not have padding bytes.
pub(crate) fn world_hash(world: &World) -> u64 {
    let mut total = 0u64;
    for (_, storage) in world.archetypes() {
        if storage.is_empty() || storage.column(Key::id()).is_err() {
            continue;
        }
        let columns = storage.columns();
        let rows_per_page = storage.rows_per_page();
        let mut page_start = 0;
        let mut page = 0;
        while page_start < storage.entity_count() {
            let runs: Vec<(u32, usize, &[u8])> = columns
                .iter()
                .filter_map(|c| {
                    let bytes = c.slice_read(c.page_range(page)).ok()?;
                    Some((c.plan().component_id, c.stride(), bytes))
                })
                .collect();
            let rows = (storage.entity_count() - page_start).min(rows_per_page);
            for row in 0..rows {
                let mut h = 0x6C61_7463_685F_7374u64;
                for &(id, stride, bytes) in &runs {
                    h = mix(h ^ u64::from(id));
                    for word in bytes[row * stride..(row + 1) * stride].chunks(8) {
                        let mut buf = [0u8; 8];
                        buf[..word.len()].copy_from_slice(word);
                        h = mix(h ^ u64::from_le_bytes(buf));
                    }
                }
                total = total.wrapping_add(h);
            }
            page_start += rows_per_page;
            page += 1;
        }
    }
    total
}
