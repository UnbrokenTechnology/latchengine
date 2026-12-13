//! Boxes in which sleeping grains are woken at the start of a tick.

use super::grain_record::{GrainRecord, ASLEEP, FALLING, WAKE_SEED};
use super::BoxWalls;
use rayon::prelude::*;

/// Make every sleeping grain whose centre lies in one of `boxes` a wake
/// seed: awake this tick, with gravity as its displacement. Returns the
/// number woken. Grains of a moving locked cluster rest on nothing and stay.
pub(crate) fn wake_in_boxes(records: &mut [GrainRecord], boxes: &[BoxWalls], gravity: [i16; 3]) -> usize {
    if boxes.is_empty() {
        return 0;
    }
    records
        .par_iter_mut()
        .filter(|r| r.flags & (ASLEEP | FALLING) == ASLEEP && boxes.iter().any(|b| b.contains(r.motion.pos)))
        .map(|r| {
            r.flags = WAKE_SEED;
            r.motion.rest = 0;
            r.disp = gravity.map(i32::from);
            r.speed = r.disp.iter().map(|d| d.unsigned_abs()).max().unwrap_or(0);
        })
        .count()
}

/// Slabs `reach` deep on both sides of every wall face that differs between
/// `old` and `new`: grains there may have rested on the old face.
pub(crate) fn changed_wall_boxes(old: &BoxWalls, new: &BoxWalls, reach: i32) -> Vec<BoxWalls> {
    let mut boxes = Vec::new();
    for a in 0..3 {
        for (face, now) in [(old.min[a], new.min[a]), (old.max[a], new.max[a])] {
            if face != now {
                let mut slab = BoxWalls { min: [i32::MIN; 3], max: [i32::MAX; 3] };
                slab.min[a] = face.saturating_sub(reach);
                slab.max[a] = face.saturating_add(reach);
                boxes.push(slab);
            }
        }
    }
    boxes
}
