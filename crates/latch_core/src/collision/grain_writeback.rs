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
    let pos_tiles = pos_col.pages_write_typed::<G::Position>()?.into_tiles(tile_rows);
    let vel_tiles = vel_col.pages_write_typed::<G::Velocity>()?.into_tiles(tile_rows);

    pos_tiles
        .into_par_iter()
        .zip(vel_tiles.into_par_iter())
        .for_each(|(pos_tile, vel_tile)| {
            debug_assert_eq!(pos_tile.start, vel_tile.start);
            let slots = &slot_of_row[pos_tile.start..pos_tile.start + pos_tile.rows.len()];
            for ((pos, vel), &slot) in pos_tile.rows.iter_mut().zip(vel_tile.rows.iter_mut()).zip(slots) {
                (*pos, *vel) = G::store(solved[slot as usize]);
            }
        });
    Ok(())
}
