//! Read all matching grains directly into the shared solver snapshot.

use super::grain_record::{GrainRecord, ASLEEP, WAKE_SEED};
use super::grain_rows::GrainRows;
use super::rest_state::{is_asleep, REST_WOKEN};
use super::{GrainComponents, ResolverError, SphereParams};
use crate::ecs::{Component, World};
use rayon::prelude::*;

/// Fill `out[row]` with each row's position, velocity, predicted
/// displacement (velocity plus gravity, in the i16 range; none for a
/// sleeping grain), grid cell and sleep flags,
/// reading only the current buffer.
pub(crate) fn snapshot_grains<G: GrainComponents>(
    world: &World,
    rows: &GrainRows,
    params: &SphereParams,
    out: &mut Vec<GrainRecord>,
) -> Result<(), ResolverError> {
    let cell_size = params.diameter;
    let mut columns = Vec::with_capacity(rows.layouts.len());
    for &(id, _) in &rows.layouts {
        let storage = world.storage(id).expect("layout gathered this tick");
        let positions = storage
            .column(G::Position::id())?
            .pages_read_typed::<G::Position>()?;
        let velocities = storage
            .column(G::Velocity::id())?
            .pages_read_typed::<G::Velocity>()?;
        columns.push((positions, velocities));
    }
    out.resize(rows.sources.len(), GrainRecord::default());
    out.par_iter_mut().enumerate().for_each(|(row, record)| {
        let (layout, local) = rows.sources[row];
        let (positions, velocities) = &columns[layout as usize];
        let motion = G::load(
            *positions.get(local as usize).unwrap(),
            *velocities.get(local as usize).unwrap(),
        );
        let asleep = is_asleep(motion.rest, &params.sleep);
        let flags = if asleep {
            ASLEEP
        } else if motion.rest == REST_WOKEN && params.sleep.ticks > 0 {
            WAKE_SEED
        } else {
            0
        };
        let disp = [0, 1, 2].map(|a| {
            if asleep {
                return 0;
            }
            (i32::from(motion.vel[a]) + i32::from(params.gravity[a]))
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX))
        });
        *record = GrainRecord {
            motion,
            disp,
            speed: disp.iter().map(|d| d.unsigned_abs()).max().unwrap_or(0),
            cell: motion.pos.map(|v| v.div_euclid(cell_size)),
            row: row as u32,
            flags,
        };
    });
    Ok(())
}
