//! Which grains touch, as groups.

use super::grain_record::ASLEEP;
use super::join_sets::JoinSets;
use super::region_partition::RegionPartition;
use rayon::prelude::*;

/// Join every two grains whose centres are within `touch` units: in
/// `touching` whatever their state, and in `locked` when both sleep with the
/// same velocity. Only start-of-tick positions are read.
pub(crate) fn link_touching(
    partition: &RegionPartition,
    touch: i64,
    cell_size: i32,
    touching: &mut JoinSets,
    locked: &mut JoinSets,
) {
    let sorted = partition.sorted();
    touching.reset(sorted.len());
    locked.reset(sorted.len());
    let (touching, locked) = (&*touching, &*locked);
    let cell = i64::from(cell_size);
    let reach = (touch + cell - 1) / cell;
    // Smallest possible distance between points `d` cells apart on one axis.
    let gap = |d: i64| (d.abs() - 1).max(0) * cell;
    sorted
        .par_iter()
        .enumerate()
        .with_min_len(1_024)
        .for_each(|(k, me)| {
            let base = partition.grid().relative(me.cell);
            // Each pair once: this grain's own row to the right, then every later row.
            for dy in 0..=reach {
                let first_dz = if dy == 0 { 0 } else { -reach };
                for dz in first_dz..=reach {
                    if gap(dy).pow(2) + gap(dz).pow(2) > touch * touch {
                        continue;
                    }
                    let own_row = dy == 0 && dz == 0;
                    let from = if own_row { base[0] } else { base[0] - reach };
                    partition.for_each_in_row(
                        [base[1] + dy, base[2] + dz],
                        from,
                        base[0] + reach,
                        |j| {
                            if own_row && j <= k {
                                return;
                            }
                            let other = &sorted[j];
                            let dist_sq: i64 = (0..3)
                                .map(|a| {
                                    (i64::from(other.motion.pos[a]) - i64::from(me.motion.pos[a]))
                                        .pow(2)
                                })
                                .sum();
                            if dist_sq > touch * touch {
                                return;
                            }
                            touching.join(k as u32, j as u32);
                            if me.flags & other.flags & ASLEEP != 0
                                && me.motion.vel == other.motion.vel
                            {
                                locked.join(k as u32, j as u32);
                            }
                        },
                    );
                }
            }
        });
}
