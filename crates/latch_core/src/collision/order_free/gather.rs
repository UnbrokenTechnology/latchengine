//! Copy spheres and links out of a world, with their keys.

use super::body::Body;
use super::link_groups::Link;
use crate::collision::{BoxWalls, DistanceLink, GrainComponents, ResolverError, SphereBody, SphereParams};
use crate::ecs::{ArchetypeId, Component, World};
use crate::scheduler::Key;
use rayon::prelude::*;

/// Fewest bodies worth a task of their own (only scheduling).
const TASK: usize = 1_024;

const ROW: &str = "every column has all rows";

/// Append every sphere in `world`'s current buffer to `out`, whatever other
/// components it has. Appends to `archetypes` each archetype with the index
/// of its first sphere in `out`; its rows follow in storage order.
pub(crate) fn gather_bodies<G: GrainComponents>(
    world: &World,
    params: &SphereParams,
    wake_boxes: &[BoxWalls],
    out: &mut Vec<Body>,
    archetypes: &mut Vec<(ArchetypeId, usize)>,
) -> Result<(), ResolverError> {
    let usual = SphereBody { diameter: params.diameter, mass: 1 };
    for &archetype in world.archetypes_with(<G::Position as Component>::id()) {
        let Some(storage) = world.storage(archetype) else { continue };
        let Ok(velocity) = storage.column(<G::Velocity as Component>::id()) else { continue };
        if storage.is_empty() {
            continue;
        }
        let key = storage.column(Key::id()).map_err(|_| ResolverError::MissingKey)?;
        let keys = key.pages_read_typed::<Key>()?;
        let positions = storage.column(<G::Position as Component>::id())?.pages_read_typed::<G::Position>()?;
        let velocities = velocity.pages_read_typed::<G::Velocity>()?;
        let shapes = match storage.column(SphereBody::id()) {
            Ok(column) => Some(column.pages_read_typed::<SphereBody>()?),
            Err(_) => None,
        };
        archetypes.push((archetype, out.len()));
        if let Some(shapes) = &shapes {
            let bad = |shape: &SphereBody| !params.can_hold(shape.diameter) || shape.mass == 0;
            if let Some((row, &shape)) = shapes.pages().iter().copied().flatten().enumerate().find(|(_, s)| bad(s)) {
                return Err(ResolverError::BadBody { key: *keys.get(row).expect(ROW), shape });
            }
        }
        // Written on every thread straight to its place: no order to fix up.
        out.par_extend((0..keys.len()).into_par_iter().with_min_len(TASK).map(|row| {
            let shape = shapes.as_ref().map_or(usual, |s| *s.get(row).expect(ROW));
            let motion = G::load(*positions.get(row).expect(ROW), *velocities.get(row).expect(ROW));
            let boxed = wake_boxes.iter().any(|b| b.contains(motion.pos));
            Body::new(keys.get(row).expect(ROW).0, motion, shape, boxed, params)
        }));
    }
    Ok(())
}

/// Append every link in `world`'s current buffer to `out`.
pub(crate) fn gather_links(world: &World, out: &mut Vec<Link>) -> Result<(), ResolverError> {
    for &archetype in world.archetypes_with(DistanceLink::id()) {
        let Some(storage) = world.storage(archetype) else { continue };
        if storage.is_empty() {
            continue;
        }
        let key = storage.column(Key::id()).map_err(|_| ResolverError::MissingKey)?;
        let keys = key.pages_read_typed::<Key>()?;
        let links = storage.column(DistanceLink::id())?.pages_read_typed::<DistanceLink>()?;
        for (keys, links) in keys.pages().iter().zip(links.pages()) {
            out.extend(keys.iter().zip(*links).map(|(key, &link)| Link { key: key.0, link }));
        }
    }
    Ok(())
}
