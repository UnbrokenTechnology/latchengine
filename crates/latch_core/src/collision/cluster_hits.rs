//! What moving locked clusters would run into this tick.

use super::grain_record::{GrainRecord, ASLEEP, FALLING};
use super::join_sets::JoinSets;
use super::region_partition::RegionPartition;
use super::sweep_toi::first_touch;
use super::vec3::{dot, offset};
use super::SphereParams;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const NEVER: u32 = f32::INFINITY.to_bits();

/// What the moving clusters hit, as one flag or number per group or grain.
#[derive(Default)]
pub(crate) struct ClusterHits {
    /// Per group of touching grains (by its root): earliest time (0..=1 of the tick, as f32 bits: these order like the
    /// numbers) the group meets something that does not give way.
    stopped_at: Vec<AtomicU32>,
    /// Per locked cluster (by its root): it meets another moving cluster at
    /// least as large.
    jolted: Vec<AtomicBool>,
    /// By sorted position: the grain, in a moving cluster, is hit by a loose
    /// grain or a smaller cluster, or lies within `LOOSENED_DIAMETERS` of one that is.
    loosened: Vec<AtomicBool>,
    /// By sorted position: the grain is awake but moves along with the
    /// clusters of its group, so it stops when they do.
    rides: Vec<AtomicBool>,
}

/// An awake grain that touches a moving cluster's group belongs to the block
/// if its velocity differs from the cluster's by at most the cluster's speed
/// divided by this (or by `wake_speed`, if that is more).
const RIDING_SHARE: i32 = 8;

/// The groups the hits are looked for in, made before the sweep.
#[derive(Clone, Copy)]
pub(crate) struct Groups<'a> {
    /// Touching grains, awake ones included.
    pub touching: &'a JoinSets,
    /// Per touching group: some grain of it stands on a wall.
    pub grounded: &'a [AtomicBool],
    /// Per touching group: the first falling grain, or `u32::MAX`.
    pub lead: &'a [AtomicU32],
    /// Locked clusters, and the number of falling grains in each.
    pub locked: &'a JoinSets,
    pub sizes: &'a [AtomicU32],
}

/// A loose grain that hits a moving cluster frees the members within this
/// many diameters of the one it hits (its neighbours and theirs).
const LOOSENED_DIAMETERS: i64 = 2;

impl ClusterHits {
    pub fn stopped_at(&self, root: u32) -> Option<f32> {
        let bits = self.stopped_at[root as usize].load(Relaxed);
        (bits != NEVER).then(|| f32::from_bits(bits))
    }

    pub fn jolted(&self, root: u32) -> bool {
        self.jolted[root as usize].load(Relaxed)
    }

    pub fn loosened(&self, k: usize) -> bool {
        self.loosened[k].load(Relaxed)
    }

    pub fn rides(&self, k: usize) -> bool {
        self.rides[k].load(Relaxed)
    }

    fn stop(&self, root: u32, t: f32) {
        self.stopped_at[root as usize].fetch_min(t.max(0.0).to_bits(), Relaxed);
    }

    fn jolt(&self, root: u32) {
        self.jolted[root as usize].store(true, Relaxed);
    }

    /// Sweep every moving cluster along its path. `FALLING` grains move by
    /// their `disp`. Awake grains that touch the group and move
    /// along with it (see `RIDING_SHARE`) count as part of it, so a block
    /// riding on loose grains stops when they do. What stops a group: a wall,
    /// a sleeping grain at rest, or an awake grain of a group that is
    /// `grounded` (it cannot give way). Every result is a minimum or a set, so
    /// it does not depend on threads.
    pub fn find(&mut self, partition: &RegionPartition, groups: Groups, params: &SphereParams) {
        let Groups {
            touching,
            grounded,
            lead,
            locked,
            sizes,
        } = groups;
        let sorted = partition.sorted();
        self.stopped_at
            .resize_with(sorted.len(), AtomicU32::default);
        self.stopped_at
            .par_iter_mut()
            .for_each(|t| *t.get_mut() = NEVER);
        self.jolted.resize_with(sorted.len(), AtomicBool::default);
        self.jolted
            .par_iter_mut()
            .for_each(|t| *t.get_mut() = false);
        self.loosened.resize_with(sorted.len(), AtomicBool::default);
        self.loosened
            .par_iter_mut()
            .for_each(|t| *t.get_mut() = false);

        self.rides.resize_with(sorted.len(), AtomicBool::default);
        self.rides.par_iter_mut().for_each(|t| *t.get_mut() = false);

        let wake = params.sleep.wake_speed;
        let near = |a: [i32; 3], b: [i32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= wake);
        // The group's velocity if the grain at `k` moves with it, else `None`.
        let carried = |k: usize| -> Option<[i32; 3]> {
            let r = &sorted[k];
            if r.flags & FALLING != 0 {
                return Some(r.disp);
            }
            if r.flags & ASLEEP != 0 {
                return None;
            }
            let first = lead[touching.root(k as u32) as usize].load(Relaxed);
            let group = sorted.get(first as usize)?.disp;
            let speed = group.iter().map(|d| d.abs()).max().unwrap_or(0);
            let tolerance = wake.max(speed / RIDING_SHARE);
            (0..3)
                .all(|a| (r.disp[a] - group[a]).abs() <= tolerance)
                .then_some(group)
        };

        // Walls, and the space the moving groups sweep.
        let sweep = (0..sorted.len())
            .into_par_iter()
            .with_min_len(1_024)
            .filter_map(|k| {
                let group = carried(k)?;
                let r = &sorted[k];
                if r.flags & ASLEEP == 0 {
                    self.rides[k].store(true, Relaxed);
                }
                for a in 0..3 {
                    if group[a] == 0 {
                        continue;
                    }
                    let (p, d) = (i64::from(r.motion.pos[a]), i64::from(r.disp[a]));
                    let (lo, hi) = (
                        i64::from(params.walls.min[a]),
                        i64::from(params.walls.max[a]),
                    );
                    let gap = if d < 0 && p + d < lo {
                        p - lo
                    } else if d > 0 && p + d > hi {
                        hi - p
                    } else {
                        continue;
                    };
                    self.stop(touching.root(k as u32), gap.max(0) as f32 / d.abs() as f32);
                }
                Some(Sweep::of(r))
            })
            .reduce_with(Sweep::merge);
        let Some(sweep) = sweep else { return };

        let reach = params.diameter;
        sorted
            .par_iter()
            .enumerate()
            .with_min_len(256)
            .for_each(|(j, other)| {
                // Displacement of the moving groups as seen from `other`.
                let rel_lo = [0, 1, 2].map(|a| sweep.slowest[a] - other.disp[a]);
                let rel_hi = [0, 1, 2].map(|a| sweep.fastest[a] - other.disp[a]);
                let asleep = other.flags & ASLEEP != 0;
                let tolerance = if asleep { 0 } else { wake };
                let with_all = (0..3).all(|a| rel_lo[a] >= -tolerance && rel_hi[a] <= tolerance);
                if with_all || !sweep.reaches(other, reach) {
                    return;
                }
                let solid = if asleep {
                    other.flags & FALLING == 0
                } else {
                    grounded[touching.root(j as u32) as usize].load(Relaxed)
                };
                // Start points from which a grain moving by `rel_lo..=rel_hi` can come within reach.
                let size = i64::from(params.diameter);
                let cell = |a: usize, v: i64| {
                    partition
                        .grid()
                        .relative_axis((i64::from(other.motion.pos[a]) + v).div_euclid(size), a)
                };
                let lo = [0, 1, 2].map(|a| cell(a, -i64::from(rel_hi[a].max(0)) - size));
                let hi = [0, 1, 2].map(|a| cell(a, -i64::from(rel_lo[a].min(0)) + size));
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        partition.for_each_in_row([y, z], lo[0], hi[0], |i| {
                            let mover = &sorted[i];
                            if i == j
                                || (!solid && mover.flags & FALLING == 0)
                                || carried(i).is_none()
                            {
                                return;
                            }
                            let r = offset(mover.motion.pos, other.motion.pos);
                            let rel = [0, 1, 2].map(|a| mover.disp[a] - other.disp[a]);
                            let q = rel.map(|v| v as f32);
                            if dot(r, q) >= 0.0 || (!asleep && near(mover.disp, other.disp)) {
                                return;
                            }
                            let Some((t, _)) = first_touch(r, q, reach as f32) else {
                                return;
                            };
                            let root = touching.root(i as u32);
                            if solid {
                                self.stop(root, t);
                            } else if asleep {
                                let (a, b) = (locked.root(i as u32), locked.root(j as u32));
                                let size = |root: u32| sizes[root as usize].load(Relaxed);
                                // The smaller one comes apart. `j`'s cluster is judged
                                // when the pair is seen from the other side.
                                if size(a) <= size(b) {
                                    self.jolt(a);
                                } else {
                                    self.loosen_around(partition, i, i64::from(params.diameter));
                                }
                            } else {
                                self.loosen_around(partition, i, size);
                            }
                        });
                    }
                }
            });
    }

    /// Mark the falling grains within `LOOSENED_DIAMETERS` of sorted grain `hit`.
    fn loosen_around(&self, partition: &RegionPartition, hit: usize, diameter: i64) {
        let sorted = partition.sorted();
        let me = &sorted[hit];
        let base = partition.grid().relative(me.cell);
        let reach = LOOSENED_DIAMETERS;
        for y in base[1] - reach..=base[1] + reach {
            for z in base[2] - reach..=base[2] + reach {
                partition.for_each_in_row([y, z], base[0] - reach, base[0] + reach, |k| {
                    let apart = [0, 1, 2]
                        .map(|a| i64::from(sorted[k].motion.pos[a]) - i64::from(me.motion.pos[a]));
                    let dist_sq: i64 = apart.iter().map(|v| v * v).sum();
                    if sorted[k].flags & FALLING != 0 && dist_sq <= (reach * diameter).pow(2) {
                        self.loosened[k].store(true, Relaxed);
                    }
                });
            }
        }
    }
}

/// Box swept by, and range of displacements of, a set of moving grains.
#[derive(Clone, Copy)]
struct Sweep {
    lo: [i64; 3],
    hi: [i64; 3],
    slowest: [i32; 3],
    fastest: [i32; 3],
}

impl Sweep {
    fn of(r: &GrainRecord) -> Self {
        let p = r.motion.pos.map(i64::from);
        let end = [0, 1, 2].map(|a| p[a] + i64::from(r.disp[a]));
        Self {
            lo: [0, 1, 2].map(|a| p[a].min(end[a])),
            hi: [0, 1, 2].map(|a| p[a].max(end[a])),
            slowest: r.disp,
            fastest: r.disp,
        }
    }

    fn merge(a: Self, b: Self) -> Self {
        Self {
            lo: [0, 1, 2].map(|k| a.lo[k].min(b.lo[k])),
            hi: [0, 1, 2].map(|k| a.hi[k].max(b.hi[k])),
            slowest: [0, 1, 2].map(|k| a.slowest[k].min(b.slowest[k])),
            fastest: [0, 1, 2].map(|k| a.fastest[k].max(b.fastest[k])),
        }
    }

    /// The path of `r`, grown by `reach`, meets the swept box.
    fn reaches(&self, r: &GrainRecord, reach: i32) -> bool {
        let path = Self::of(r);
        let reach = i64::from(reach);
        (0..3).all(|a| path.hi[a] + reach >= self.lo[a] && path.lo[a] - reach <= self.hi[a])
    }
}
