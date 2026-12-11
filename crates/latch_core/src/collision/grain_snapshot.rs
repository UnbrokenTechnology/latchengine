//! Copy every grain of an archetype out of the current buffer.

use super::grain_record::GrainRecord;
use super::{GrainComponents, ResolverError};
use crate::ecs::{ArchetypeStorage, Component};
use rayon::prelude::*;

/// Fill `out[row]` with each row's position, velocity and grid cell, reading
/// the current buffer one page at a time (one rayon task per page).
pub(crate) fn snapshot_grains<G: GrainComponents>(
    storage: &ArchetypeStorage,
    cell_size: i32,
    out: &mut Vec<GrainRecord>,
) -> Result<(), ResolverError> {
    let positions = storage
        .column(<G::Position as Component>::id())?
        .pages_read_typed::<G::Position>()?;
    let velocities = storage
        .column(<G::Velocity as Component>::id())?
        .pages_read_typed::<G::Velocity>()?;
    let ids = storage.entity_id_pages()?;

    // Every row is overwritten below; only a length change needs filling.
    out.resize(storage.entity_count(), GrainRecord::default());
    out.par_chunks_mut(storage.rows_per_page())
        .enumerate()
        .for_each(|(page, records)| {
            let first_row = ids.page_start(page);
            let page_pos = positions.pages()[page];
            let page_vel = velocities.pages()[page];
            let page_ids = ids.pages()[page];
            for (slot, record) in records.iter_mut().enumerate() {
                let motion = G::load(page_pos[slot], page_vel[slot]);
                *record = GrainRecord {
                    motion,
                    cell: [
                        motion.pos[0].div_euclid(cell_size),
                        motion.pos[1].div_euclid(cell_size),
                    ],
                    row: (first_row + slot) as u32,
                    jitter_sign: if page_ids[slot] % 2 == 0 { -1 } else { 1 },
                };
            }
        });
    Ok(())
}
