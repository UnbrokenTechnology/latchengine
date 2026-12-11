//! Copy every grain of an archetype out of the current buffer.

use super::grain_record::GrainRecord;
use super::{GrainComponents, ResolverError, SphereParams};
use crate::ecs::{ArchetypeStorage, Component};
use rayon::prelude::*;

/// Fill `out[row]` with each row's position, velocity, predicted
/// displacement (velocity plus gravity, in the i16 range) and grid cell,
/// reading the current buffer one page at a time (one rayon task per page).
pub(crate) fn snapshot_grains<G: GrainComponents>(
    storage: &ArchetypeStorage,
    params: &SphereParams,
    out: &mut Vec<GrainRecord>,
) -> Result<(), ResolverError> {
    let cell_size = params.diameter;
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
            for (slot, record) in records.iter_mut().enumerate() {
                let motion = G::load(page_pos[slot], page_vel[slot]);
                let disp = [0, 1, 2].map(|a| {
                    (i32::from(motion.vel[a]) + i32::from(params.gravity[a]))
                        .clamp(i32::from(i16::MIN), i32::from(i16::MAX))
                });
                *record = GrainRecord {
                    motion,
                    disp,
                    speed: disp.iter().map(|d| d.unsigned_abs()).max().unwrap_or(0),
                    cell: motion.pos.map(|v| v.div_euclid(cell_size)),
                    row: (first_row + slot) as u32,
                };
            }
        });
    Ok(())
}
