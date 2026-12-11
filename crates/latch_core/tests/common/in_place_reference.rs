//! The resolver poc4 used before regions, kept only to compare against.
//!
//! Spatial-hash relations, then `iterations` in-place Gauss-Seidel sweeps
//! over the whole next-buffer column in row order, one thread. It takes a
//! whole-archetype slice, so it only runs while the archetype fits in one
//! page (the bug of issue #8); this port returns `None` otherwise.

use super::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{resolve_grain, DiscParams, GrainComponents};
use latch_core::ecs::{
    Component, RelationAccelerator, RelationBuffer, RelationType, SpatialHashConfig,
    SpatialHashGrid, World,
};

const CONTACT: RelationType = RelationType::new(1);

/// Timings and counts of one reference pass.
pub struct ReferencePass {
    pub contacts: u64,
    pub rebuild: std::time::Duration,
    pub solve: std::time::Duration,
}

/// Reads the current buffer, writes the next one (call `swap_buffers` after),
/// like the region resolver. `None` if the archetype spans several pages.
pub fn in_place_resolve(world: &mut World, params: &DiscParams, iterations: usize) -> Option<ReferencePass> {
    // poc4: cells of one radius, contacts up to one diameter.
    let config = SpatialHashConfig::new(Pos::id(), params.diameter / 2, params.diameter, CONTACT);
    let mut grid = SpatialHashGrid::new(config);
    let mut relations = RelationBuffer::new(2048, 256);
    let started = std::time::Instant::now();
    grid.rebuild(world, &mut relations);
    let rebuild = started.elapsed();

    let started = std::time::Instant::now();
    let mut single_page = true;
    world.for_each(&[Pos::id(), Vel::id()], |storage| {
        let n = storage.entity_count();
        let Ok(ids) = storage.entity_ids_slice(0..n).map(|s| s.to_vec()) else {
            single_page = false;
            return;
        };
        let (pos_col, vel_col) = storage.columns_mut_pair(Pos::id(), Vel::id()).unwrap();
        let (pos_r, pos_w) = pos_col.slice_rw_typed::<Pos>(0..n).unwrap();
        let (vel_r, vel_w) = vel_col.slice_rw_typed::<Vel>(0..n).unwrap();
        pos_w.copy_from_slice(pos_r);
        vel_w.copy_from_slice(vel_r);
        for _ in 0..iterations {
            for row in 0..n {
                let jitter = if ids[row] % 2 == 0 { -1.0 } else { 1.0 };
                let neighbours = relations.relations_for_entity_id(ids[row]);
                let me = Sand::load(pos_w[row], vel_w[row]);
                let pos_view: &[Pos] = pos_w;
                let solved = resolve_grain(
                    params,
                    me,
                    jitter,
                    neighbours
                        .iter()
                        .filter_map(|rel| rel.other_location)
                        .map(|loc| [pos_view[loc.row].x, pos_view[loc.row].y]),
                );
                let (p, v): (Pos, Vel) = Sand::store(solved);
                pos_w[row] = p;
                vel_w[row] = v;
            }
        }
    });
    let solve = started.elapsed();
    single_page.then_some(ReferencePass { contacts: relations.len() as u64, rebuild, solve })
}
