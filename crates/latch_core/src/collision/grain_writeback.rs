//! Write solved grains into the next buffer, one page-local tile per task.

use super::{GrainComponents, GrainMotion, ResolverError};
use crate::ecs::{ArchetypeStorage, Component};
use rayon::prelude::*;

/// Row `r` of the next buffer receives `solved[slot_of_row[r]]`.
pub(crate) fn write_back<G: GrainComponents>(
    storage: &mut ArchetypeStorage,
    solved: &[GrainMotion],
    slot_of_row: &[u32],
    tile_rows: usize,
) -> Result<(), ResolverError> {
    let (pos_col, vel_col) = storage.columns_mut_pair(
        <G::Position as Component>::id(),
        <G::Velocity as Component>::id(),
    )?;
    let pos_pages = pos_col.pages_write_typed::<G::Position>()?.into_par_pages();
    let vel_pages = vel_col.pages_write_typed::<G::Velocity>()?.into_par_pages();

    pos_pages.zip(vel_pages).for_each(|(pos_page, vel_page)| {
        debug_assert_eq!(pos_page.start, vel_page.start);
        let slots = &slot_of_row[pos_page.start..pos_page.start + pos_page.rows.len()];
        let pos_tiles = pos_page.rows.par_chunks_mut(tile_rows);
        let vel_tiles = vel_page.rows.par_chunks_mut(tile_rows);
        pos_tiles.zip(vel_tiles).zip(slots.par_chunks(tile_rows)).for_each(|((pos, vel), slots)| {
            for ((pos, vel), &slot) in pos.iter_mut().zip(vel).zip(slots) {
                (*pos, *vel) = G::store(solved[slot as usize]);
            }
        });
    });
    Ok(())
}
