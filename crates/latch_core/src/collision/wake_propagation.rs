//! Wake every sleeping grain resting on a woken one, in the same tick.

use super::grain_record::{GrainRecord, ASLEEP, FALLING, WAKE_SEED};
use super::parts::Parts;
use super::region_partition::RegionPartition;
use rayon::prelude::*;

/// What waking works in, kept from tick to tick.
#[derive(Default)]
pub(crate) struct WakeSpread {
    front: Vec<u32>,
    next: Vec<u32>,
    parts: Parts<u32>,
}

/// Grains per task when looking for seeds, and when looking around them.
const SEEDS: usize = 4_096;
const AROUND: usize = 64;

/// Starting from the seeds (woken grains), walk to every grain whose centre
/// is within `contact` of a reached grain and above it (against `gravity`),
/// round after round until none is left, and wake the sleeping ones: a
/// pile whose floor is removed wakes completely in one tick, also through
/// awake grains lying between sleeping ones. Reached grains are flagged
/// `WAKE_SEED` (visited). Woken grains get `gravity` as this
/// tick's displacement. Rounds run in parallel; each round's result is a
/// set, so it does not depend on the thread count. Returns the number woken.
pub(crate) fn propagate_wake(partition: &mut RegionPartition, contact: i64, gravity: [i16; 3], cell_size: i32, memory: &mut WakeSpread) -> usize {
    if gravity == [0; 3] {
        return 0; // nothing rests on anything
    }
    let WakeSpread { front, next, parts } = memory;
    front.clear();
    let sorted = partition.sorted();
    let is_seed = |&k: &u32| sorted[k as usize].flags & WAKE_SEED != 0;
    parts.gather(sorted.len(), SEEDS, true, front, |range, seeds| seeds.extend((range.start as u32..range.end as u32).filter(is_seed)));
    let mut woken = 0;
    while !front.is_empty() {
        next.clear();
        parts.gather(front.len(), AROUND, true, next, |range, found| {
            front[range].iter().for_each(|&k| resting_on(partition, k as usize, contact, gravity, cell_size, found));
        });
        next.par_sort_unstable();
        next.dedup();
        let sorted = partition.sorted_mut();
        for &k in &*next {
            let record = &mut sorted[k as usize];
            if record.flags & ASLEEP != 0 {
                wake(record, gravity);
                woken += 1;
            }
            record.flags |= WAKE_SEED;
            record.motion.rest = 0; // its support moved: count rest afresh
        }
        std::mem::swap(front, next);
    }
    woken
}

fn wake(record: &mut GrainRecord, gravity: [i16; 3]) {
    record.flags &= !ASLEEP;
    record.motion.rest = 0;
    record.disp = gravity.map(i32::from);
    record.speed = record.disp.iter().map(|d| d.unsigned_abs()).max().unwrap_or(0);
}

/// Add to `out` the sorted positions of grains not reached yet within
/// `contact` of grain `k` and above it, from the 27 cells around its cell.
fn resting_on(partition: &RegionPartition, k: usize, contact: i64, gravity: [i16; 3], cell_size: i32, out: &mut Vec<u32>) {
    let sorted = partition.sorted();
    let grid = partition.grid();
    let me = &sorted[k];
    let up = gravity.map(|g| -i64::from(g));
    let reach = contact.div_euclid(i64::from(cell_size)) + 1;
    let base = grid.relative(me.cell);
    for dy in -reach..=reach {
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                let cell = [base[0] + dx, base[1] + dy, base[2] + dz];
                for j in partition.cell_at(cell) {
                    let other = &sorted[j];
                    // Visited, or in a moving locked cluster (which rests on nothing).
                    if other.flags & (WAKE_SEED | FALLING) != 0 {
                        continue;
                    }
                    let d = [0, 1, 2].map(|a| i64::from(other.motion.pos[a]) - i64::from(me.motion.pos[a]));
                    let dist_sq: i64 = d.iter().map(|v| v * v).sum();
                    let height: i64 = (0..3).map(|a| d[a] * up[a]).sum();
                    if dist_sq <= contact * contact && height > 0 {
                        out.push(j as u32);
                    }
                }
            }
        }
    }
}
