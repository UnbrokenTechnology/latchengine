//! One grain as the order-free solver sees it.

use crate::collision::rest_state::{is_asleep, REST_WOKEN};
use crate::collision::{GrainMotion, SphereParams};

/// A grain at the start of the tick. Built from its own stored state only
/// (never from a neighbour's), so every server builds the same body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    /// Stable identity; the only thing ties are broken by.
    pub key: u64,
    pub motion: GrainMotion,
    /// Displacement over the tick if nothing but the walls is in the way.
    pub disp: [i32; 3],
    /// Sleeping: does not move this tick.
    pub asleep: bool,
    /// Woken last tick, or by a box this tick: what rests on it wakes.
    pub wakes_above: bool,
}

impl Body {
    /// `boxed`: a wake box holds the grain this tick.
    pub fn new(key: u64, motion: GrainMotion, boxed: bool, params: &SphereParams) -> Self {
        let sleeping = is_asleep(motion.rest, &params.sleep);
        let asleep = sleeping && !boxed;
        let disp = [0, 1, 2].map(|a| {
            if asleep {
                return 0;
            }
            let (lo, hi) = (i64::from(params.walls.min[a]), i64::from(params.walls.max[a]));
            let free = (i32::from(motion.vel[a]) + i32::from(params.gravity[a]))
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX));
            let start = i64::from(motion.pos[a]);
            let end = (start + i64::from(free)).max(lo).min(hi);
            (end - start).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        });
        let woken = motion.rest == REST_WOKEN && params.sleep.ticks > 0;
        Self { key, motion, disp, asleep, wakes_above: woken || (sleeping && boxed) }
    }
}
