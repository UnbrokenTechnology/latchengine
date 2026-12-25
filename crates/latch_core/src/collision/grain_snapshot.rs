//! Read all matching grains directly into the shared solver snapshot.

use super::grain_record::{GrainRecord, ASLEEP, WAKE_SEED};
use super::grain_rows::GrainRows;
use super::rest_state::{is_asleep, REST_WOKEN};
use super::{GrainComponents, GrainMotion, ResolverError, SphereParams};
use crate::ecs::{Component, World};
use rayon::prelude::*;

/// Fewest grains worth a task of their own (only scheduling).
const TASK: usize = 1_024;

/// Fill `out[row]` with each row's position, velocity, predicted
/// displacement (velocity plus gravity, in the i16 range; none for a
/// sleeping grain), grid cell and sleep flags,
/// reading only the current buffer. `stored` is only memory: the grains as
/// they are stored, one layout after the other.
pub(crate) fn snapshot_grains<G: GrainComponents>(
    world: &World,
    rows: &GrainRows,
    params: &SphereParams,
    stored: &mut Vec<GrainMotion>,
    out: &mut Vec<GrainRecord>,
) -> Result<(), ResolverError> {
    let cell_size = params.diameter;
    stored.clear();
    for (id, range) in &rows.layouts {
        let storage = world.storage(*id).expect("layout gathered this tick");
        let positions = storage
            .column(G::Position::id())?
            .pages_read_typed::<G::Position>()?;
        let velocities = storage
            .column(G::Velocity::id())?
            .pages_read_typed::<G::Velocity>()?;
        stored.par_extend((0..range.len()).into_par_iter().with_min_len(TASK).map(|row| {
            G::load(*positions.get(row).unwrap(), *velocities.get(row).unwrap())
        }));
    }
    out.resize(rows.sources.len(), GrainRecord::default());
    out.par_iter_mut().enumerate().for_each(|(row, record)| {
        let motion = stored[rows.storage_row(row)];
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
