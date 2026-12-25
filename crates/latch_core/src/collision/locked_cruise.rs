//! The cheap tick of a world in which every grain is locked.

use super::floor_contact::stands_on_wall;
use super::locked_cluster::LockedCluster;
use super::locked_sleep::{fall_step, locked_motion, LockedSleep};
use super::region_partition::RegionPartition;
use super::{GrainComponents, GrainMotion, ResolverError, SphereParams};
use crate::ecs::{ArchetypeId, ArchetypeStorage, Component, World};
use std::ops::Range;
use rayon::prelude::*;

/// More groups than this are not worth comparing pair by pair.
const MAX_GROUPS: usize = 64;

/// Grains that touch, as one box with one velocity.
#[derive(Clone, Copy, Debug)]
struct Group {
    lo: [i32; 3],
    hi: [i32; 3],
    velocity: [i16; 3],
}

/// What the last tick left, when it left every grain locked and no two
/// groups near each other: then the next tick needs no grid and no contact
/// search. It only speeds up what the full tick would compute: the grains'
/// stored state is compared with it first, and any difference (a rollback, a
/// spawn, a grain moved by the game) falls back to the full tick.
#[derive(Default)]
pub(crate) struct LockedCruise {
    valid: bool,
    groups: Vec<Group>,
    /// By storage row: position, and index into `groups`.
    rows: Vec<([i32; 3], u32)>,
    /// Group of each cluster in the resolver's list.
    cluster_group: Vec<u32>,
    /// Group of each root of touching grains, or `NONE`.
    group_of_root: Vec<u32>,
}

const NONE: u32 = u32::MAX;

impl LockedCruise {
    pub fn forget(&mut self) {
        self.valid = false;
    }

    /// Remember the state a full tick left: every grain slept through it.
    pub fn learn(
        &mut self,
        partition: &RegionPartition,
        slots: &[u32],
        locked: &LockedSleep,
        params: &SphereParams,
    ) {
        self.valid = false;
        self.groups.clear();
        self.cluster_group.clear();
        let sorted = partition.sorted();
        self.group_of_root.clear();
        self.group_of_root.resize(sorted.len(), NONE);
        for (cluster, root) in locked.clusters() {
            let next = self.groups.len() as u32;
            let known = &mut self.group_of_root[*root as usize];
            let group = if *known == NONE { next } else { *known };
            if group == next {
                if self.groups.len() == MAX_GROUPS {
                    return;
                }
                *known = next;
                self.groups.push(Group {
                    lo: [i32::MAX; 3],
                    hi: [i32::MIN; 3],
                    velocity: cluster.velocity,
                });
            } else if self.groups[group as usize].velocity != cluster.velocity {
                return;
            }
            self.cluster_group.push(group);
        }
        if sorted.iter().any(|r| r.motion.rest != params.sleep.ticks) {
            return;
        }
        self.rows.resize(sorted.len(), ([0; 3], 0));
        let group_of_root = &self.group_of_root;
        self.rows
            .par_iter_mut()
            .zip(slots)
            .for_each(|(row, &slot)| {
                let pos = locked_motion(&sorted[slot as usize], &params.walls).pos;
                *row = (pos, group_of_root[locked.group_of(slot as usize) as usize]);
            });
        let empty = || [([i32::MAX; 3], [i32::MIN; 3]); MAX_GROUPS];
        let boxes = self
            .rows
            .par_chunks(16_384)
            .fold(empty, |mut boxes, rows| {
                for (pos, group) in rows {
                    let b = &mut boxes[*group as usize];
                    *b = grow(*b, (*pos, *pos));
                }
                boxes
            })
            .reduce(empty, |mut a, b| {
                a.iter_mut().zip(b).for_each(|(a, b)| *a = grow(*a, b));
                a
            });
        for (group, (lo, hi)) in self.groups.iter_mut().zip(boxes) {
            (group.lo, group.hi) = (lo, hi);
        }
        self.valid = true;
    }

    /// Run the tick if every grain stays locked through it. Returns the
    /// number of grains in moving clusters, or `None` (nothing written that
    /// the full tick does not overwrite) if the full tick has to run.
    pub fn run<G: GrainComponents>(
        &mut self,
        world: &mut World,
        layouts: &[(ArchetypeId, Range<usize>)],
        params: &SphereParams,
        tile_rows: usize,
        clusters: &mut [LockedCluster],
    ) -> Result<Option<usize>, ResolverError> {
        if !self.valid {
            return Ok(None);
        }
        let Some(steps) = self.steps(params) else {
            return Ok(None);
        };
        // Validate every layout before advancing any part of a group.
        for (id, range) in layouts {
            let storage = world.storage(*id).expect("layout gathered this tick");
            if !self.matches::<G>(storage, range.clone(), params)? {
                return Ok(None);
            }
        }
        let mut falling = 0;
        for (id, range) in layouts {
            let storage = world.storage_mut(*id).expect("layout gathered this tick");
            falling += Self::advance::<G>(storage, &mut self.rows[range.clone()], &steps, params.sleep.ticks, tile_rows)?;
        }
        for (group, step) in self.groups.iter_mut().zip(&steps) {
            group.velocity = *step;
            (group.lo, group.hi) = moved(group, *step);
        }
        for (cluster, group) in clusters.iter_mut().zip(&self.cluster_group) {
            cluster.velocity = steps[*group as usize];
        }
        Ok(Some(falling))
    }

    fn advance<G: GrainComponents>(
        storage: &mut ArchetypeStorage,
        rows: &mut [([i32; 3], u32)],
        steps: &[[i16; 3]],
        rest: u16,
        tile_rows: usize,
    ) -> Result<usize, ResolverError> {
        let rows_per_page = storage.rows_per_page();
        let (pos_col, vel_col) = storage.columns_mut_pair(
            <G::Position as Component>::id(),
            <G::Velocity as Component>::id(),
        )?;
        let pos_pages = pos_col.pages_write_typed::<G::Position>()?.into_par_pages();
        let vel_pages = vel_col.pages_write_typed::<G::Velocity>()?.into_par_pages();
        let falling = pos_pages
            .zip(vel_pages)
            .zip(rows.par_chunks_mut(rows_per_page))
            .flat_map(|((pos, vel), rows)| {
                let pos = pos.rows.par_chunks_mut(tile_rows);
                let vel = vel.rows.par_chunks_mut(tile_rows);
                rows.par_chunks_mut(tile_rows).zip(pos).zip(vel)
            })
            .map(|((rows, pos_tile), vel_tile)| {
                let mut falling = 0;
                for (((at, group), pos), vel) in rows
                    .iter_mut()
                    .zip(pos_tile.iter_mut())
                    .zip(vel_tile.iter_mut())
                {
                    let step = steps[*group as usize];
                    *at = [0, 1, 2].map(|a| at[a] + i32::from(step[a]));
                    falling += usize::from(step != [0; 3]);
                    (*pos, *vel) = G::store(GrainMotion {
                        pos: *at,
                        vel: step,
                        rest,
                        frac: [0; 3],
                    });
                }
                falling
            })
            .sum();
        Ok(falling)
    }

    /// Each group's step this tick, or `None` if one of them may hit
    /// something: a wall, or another group's box.
    fn steps(&self, params: &SphereParams) -> Option<Steps> {
        let slack = params.sleep.rest_overlap.max(0);
        let mut steps = [[0; 3]; MAX_GROUPS];
        for (g, step) in self.groups.iter().zip(&mut steps) {
            let held = g.velocity == [0; 3] && stands_on_wall(g.lo, g.hi, params, slack);
            if held || params.gravity == [0; 3] {
                continue;
            }
            *step = fall_step(g.velocity, params.gravity);
            let clear = (0..3).all(|a| {
                let d = i64::from(step[a]);
                d == 0
                    || (i64::from(g.lo[a]) + d >= i64::from(params.walls.min[a])
                        && i64::from(g.hi[a]) + d <= i64::from(params.walls.max[a]))
            });
            if !clear {
                return None;
            }
        }
        let reach = i64::from(LockedSleep::touch(params));
        for (i, a) in self.groups.iter().enumerate() {
            for (j, b) in self.groups.iter().enumerate().skip(i + 1) {
                if steps[i] == steps[j] {
                    continue;
                }
                let (a, b) = (swept(a, steps[i]), swept(b, steps[j]));
                if (0..3).all(|k| {
                    i64::from(a.0[k]) <= i64::from(b.1[k]) + reach
                        && i64::from(b.0[k]) <= i64::from(a.1[k]) + reach
                }) {
                    return None;
                }
            }
        }
        Some(steps)
    }

    /// The current buffer holds exactly the state remembered.
    fn matches<G: GrainComponents>(
        &self,
        storage: &ArchetypeStorage,
        range: Range<usize>,
        params: &SphereParams,
    ) -> Result<bool, ResolverError> {
        let positions = storage
            .column(<G::Position as Component>::id())?
            .pages_read_typed::<G::Position>()?;
        let velocities = storage
            .column(<G::Velocity as Component>::id())?
            .pages_read_typed::<G::Velocity>()?;
        Ok(self.rows[range]
            .par_chunks(storage.rows_per_page())
            .enumerate()
            .all(|(page, rows)| {
                let positions = positions.pages().get(page).expect("as many pages");
                let velocities = velocities.pages().get(page).expect("as many pages");
                let state = positions.iter().zip(velocities);
                rows.iter().zip(state).all(|((pos, group), (p, v))| {
                    let vel = self.groups[*group as usize].velocity;
                    G::load(*p, *v)
                        == GrainMotion {
                            pos: *pos,
                            vel,
                            rest: params.sleep.ticks,
                            frac: [0; 3],
                        }
                })
            }))
    }
}

/// By group.
type Steps = [[i16; 3]; MAX_GROUPS];

type Corners = ([i32; 3], [i32; 3]);

fn grow(a: Corners, b: Corners) -> Corners {
    (
        [0, 1, 2].map(|k| a.0[k].min(b.0[k])),
        [0, 1, 2].map(|k| a.1[k].max(b.1[k])),
    )
}

fn moved(g: &Group, step: [i16; 3]) -> Corners {
    let by = |v: [i32; 3]| [0, 1, 2].map(|a| v[a] + i32::from(step[a]));
    (by(g.lo), by(g.hi))
}

fn swept(g: &Group, step: [i16; 3]) -> Corners {
    grow((g.lo, g.hi), moved(g, step))
}
