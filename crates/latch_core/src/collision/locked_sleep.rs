//! Locked sleeping: sleeping grains that touch move as one body.

use super::cluster_hits::{ClusterHits, Groups};
use super::floor_contact::stands_on_wall;
use super::grain_record::{GrainRecord, AIRBORNE, ASLEEP, FALLING, LANDING};
use super::join_sets::JoinSets;
use super::locked_cluster::LockedCluster;
use super::region_partition::RegionPartition;
use super::touch_links::link_touching;
use super::SphereParams;
use crate::fixed::UNIT;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

/// Decides, before the solve, how the sleeping grains move this tick.
///
/// - **Lock**: sleeping grains (at rest for `SleepParams::ticks` ticks) whose
///   centres are within diameter + `rest_overlap` form one cluster.
/// - **Fall**: a cluster with no chain of touching grains down to a wall
///   that carries weight has lost its support. From that tick on all its
///   grains get gravity and move by the same whole number of units.
/// - **Unlock**: when a moving cluster meets something solid (a wall, or a
///   grain that stands on one, directly or through others), it moves up to it
///   as one body, loses its velocity (contacts here have no bounce) and all
///   its grains wake. Awake grains that touch it and move along with it are
///   part of the block and stop too. When two moving clusters meet, all grains of the smaller
///   one (of both, if equal) wake with the velocity they have. A loose grain
///   in flight or a smaller cluster that hits a cluster wakes the members
///   within two diameters of the one it hits; the rest stays locked and is
///   not slowed. The solver takes over from there.
///
/// Awake grains of a group in flight are marked `AIRBORNE`: the solver does
/// not brake them, so they keep pace with the clusters they touch.
///
/// Everything is a function of the grains' stored state and the parameters,
/// so a saved tick replays. Scratch is kept only to reuse its memory.
#[derive(Default)]
pub(crate) struct LockedSleep {
    /// Groups of touching grains, awake ones included.
    touching: JoinSets,
    /// Locked clusters.
    locked: JoinSets,
    grounded: Vec<AtomicBool>,
    /// Per touching group: smallest sorted position of a falling grain.
    lead: Vec<AtomicU32>,
    hits: ClusterHits,
    cluster_grains: Vec<AtomicU32>,
    cluster_key: Vec<AtomicU64>,
}

/// Grains of moving clusters after [`LockedSleep::plan`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LockedMotion {
    pub falling: usize,
    /// Woken because their cluster hit something.
    pub unlocked: usize,
}

impl LockedSleep {
    /// Centre distance up to which two grains count as touching.
    pub fn touch(params: &SphereParams) -> i32 {
        params
            .diameter
            .saturating_add(params.sleep.rest_overlap.max(0))
    }

    /// Mark the grains in flight, and the sleeping ones that move this tick
    /// (`FALLING`, with their displacement), and unlock the clusters that hit something.
    pub fn plan(&mut self, partition: &mut RegionPartition, params: &SphereParams) -> LockedMotion {
        let grains = partition.sorted().len();
        link_touching(
            partition,
            i64::from(Self::touch(params)),
            params.diameter,
            &mut self.touching,
            &mut self.locked,
        );
        self.find_grounded(partition.sorted(), params);
        self.lead.resize_with(grains, AtomicU32::default);
        self.lead
            .par_iter_mut()
            .for_each(|v| *v.get_mut() = u32::MAX);

        self.cluster_grains.resize_with(grains, AtomicU32::default);
        self.cluster_grains
            .par_iter_mut()
            .for_each(|v| *v.get_mut() = 0);

        let groups = Groups {
            touching: &self.touching,
            grounded: &self.grounded,
            lead: &self.lead,
            locked: &self.locked,
            sizes: &self.cluster_grains,
        };
        let touching = groups.touching;
        let falling = partition
            .sorted_mut()
            .par_iter_mut()
            .enumerate()
            .filter_map(|(k, r)| {
                let root = touching.root(k as u32) as usize;
                let held = params.gravity == [0; 3] || groups.grounded[root].load(Relaxed);
                if !held {
                    r.flags |= AIRBORNE;
                }
                if r.flags & ASLEEP == 0
                    || params.gravity == [0; 3]
                    || (held && r.motion.vel == [0; 3])
                {
                    return None;
                }
                r.flags |= FALLING;
                set_disp(r, fall_step(r.motion.vel, params.gravity).map(i32::from));
                groups.lead[root].fetch_min(k as u32, Relaxed);
                groups.sizes[groups.locked.root(k as u32) as usize].fetch_add(1, Relaxed);
                Some(())
            })
            .count();
        if falling == 0 {
            return LockedMotion::default();
        }

        self.hits.find(partition, groups, params);
        let hits = &self.hits;
        let unlocked = partition
            .sorted_mut()
            .par_iter_mut()
            .enumerate()
            .filter_map(|(k, r)| {
                let was_locked = r.flags & FALLING != 0;
                if !was_locked && !hits.rides(k) {
                    return None;
                }
                if let Some(t) = hits.stopped_at(touching.root(k as u32)) {
                    r.flags = ASLEEP | FALLING | LANDING;
                    // The time is rounded down, by less than one step: one
                    // step more reaches the whole unit where it touches.
                    let t = i64::from(t) + 1;
                    set_disp(r, r.disp.map(|d| (i64::from(d) * t / UNIT) as i32));
                } else if was_locked
                    && (hits.jolted(groups.locked.root(k as u32)) || hits.loosened(k))
                {
                    r.flags = AIRBORNE;
                    r.motion.rest = 0;
                } else {
                    return None;
                }
                was_locked.then_some(())
            })
            .count();
        LockedMotion {
            falling: falling - unlocked,
            unlocked,
        }
    }

    fn find_grounded(&mut self, sorted: &[GrainRecord], params: &SphereParams) {
        self.grounded.resize_with(sorted.len(), AtomicBool::default);
        self.grounded
            .par_iter_mut()
            .for_each(|g| *g.get_mut() = false);
        let slack = params.sleep.rest_overlap.max(0);
        let (touching, grounded) = (&self.touching, &self.grounded);
        sorted.par_iter().enumerate().for_each(|(k, r)| {
            if stands_on_wall(r.motion.pos, r.motion.pos, params, slack) {
                grounded[touching.root(k as u32) as usize].store(true, Relaxed);
            }
        });
    }

    /// The clusters that stay locked through this tick, by ascending key,
    /// and the touching group (root) of each. `key_of` names the grain in a
    /// solver row. Call after [`plan`](Self::plan) and after waking grains.
    pub fn clusters(
        &mut self,
        partition: &RegionPartition,
        key_of: impl Fn(u32) -> u64 + Sync,
    ) -> Vec<(LockedCluster, u32)> {
        let sorted = partition.sorted();
        self.cluster_grains
            .resize_with(sorted.len(), AtomicU32::default);
        self.cluster_grains
            .par_iter_mut()
            .for_each(|v| *v.get_mut() = 0);
        self.cluster_key
            .resize_with(sorted.len(), AtomicU64::default);
        self.cluster_key
            .par_iter_mut()
            .for_each(|v| *v.get_mut() = u64::MAX);
        let (grains, keys, locked) = (&self.cluster_grains, &self.cluster_key, &self.locked);
        sorted
            .par_iter()
            .enumerate()
            .filter(|(_, r)| stays_locked(r))
            .for_each(|(k, r)| {
                let root = locked.root(k as u32) as usize;
                grains[root].fetch_add(1, Relaxed);
                keys[root].fetch_min(key_of(r.row), Relaxed);
            });
        let mut out: Vec<(LockedCluster, u32)> = (0..sorted.len())
            .into_par_iter()
            .filter(|&root| grains[root].load(Relaxed) > 0)
            .map(|root| {
                let cluster = LockedCluster {
                    key: keys[root].load(Relaxed),
                    grains: grains[root].load(Relaxed),
                    velocity: shared_velocity(&sorted[root]),
                };
                (cluster, self.touching.root(root as u32))
            })
            .collect();
        out.par_sort_unstable_by_key(|(c, _)| c.key);
        out
    }

    /// Root of the touching group of sorted grain `k`.
    #[inline]
    pub fn group_of(&self, k: usize) -> u32 {
        self.touching.root(k as u32)
    }
}

/// Velocity of a falling cluster after one more tick of gravity, which is
/// also its whole-unit step over the tick.
pub(crate) fn fall_step(velocity: [i16; 3], gravity: [i16; 3]) -> [i16; 3] {
    [0, 1, 2].map(|a| velocity[a].saturating_add(gravity[a]))
}

fn set_disp(record: &mut GrainRecord, disp: [i32; 3]) {
    record.disp = disp;
    record.speed = disp.iter().map(|d| d.unsigned_abs()).max().unwrap_or(0);
}

fn stays_locked(record: &GrainRecord) -> bool {
    record.flags & ASLEEP != 0 && record.flags & LANDING == 0
}

/// Velocity of the cluster whose root is `root` (the root itself may have
/// been woken, but only in a cluster at rest).
fn shared_velocity(root: &GrainRecord) -> [i16; 3] {
    if root.flags & FALLING != 0 {
        root.disp.map(|d| d as i16)
    } else {
        [0; 3]
    }
}

/// End of the tick for a grain that slept through it: moved with its
/// cluster, or where it was.
pub(crate) fn locked_motion(record: &GrainRecord, walls: &super::BoxWalls) -> super::GrainMotion {
    if record.flags & FALLING == 0 {
        return super::GrainMotion {
            vel: [0; 3],
            frac: [0; 3],
            record: Default::default(),
            ..record.motion
        };
    }
    let pos = [0, 1, 2].map(|a| {
        let end = i64::from(record.motion.pos[a]) + i64::from(record.disp[a]);
        end.clamp(i64::from(walls.min[a]), i64::from(walls.max[a])) as i32
    });
    if record.flags & LANDING != 0 {
        super::GrainMotion {
            pos,
            vel: [0; 3],
            rest: 0,
            frac: [0; 3],
            record: Default::default(),
        }
    } else {
        super::GrainMotion {
            pos,
            vel: record.disp.map(|d| d as i16),
            rest: record.motion.rest,
            frac: [0; 3],
            record: Default::default(),
        }
    }
}
