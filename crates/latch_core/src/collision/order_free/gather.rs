//! Copy spheres and links out of a world, with their keys.

use super::body::Body;
use super::link_groups::Link;
use crate::collision::{BoxWalls, DistanceLink, GrainComponents, ResolverError, SphereBody, SphereParams};
use crate::ecs::{ArchetypeId, Component, World};
use crate::scheduler::Key;

/// Append every sphere in `world`'s current buffer to `out`, whatever other
/// components it has. Returns each archetype with the index of its first
/// sphere in `out`; its rows follow in storage order.
pub(crate) fn gather_bodies<G: GrainComponents>(
    world: &World,
    params: &SphereParams,
    wake_boxes: &[BoxWalls],
    out: &mut Vec<Body>,
) -> Result<Vec<(ArchetypeId, usize)>, ResolverError> {
    let usual = SphereBody { diameter: params.diameter, mass: 1 };
    let mut archetypes = Vec::new();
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
        for (page, ((keys, positions), velocities)) in keys.pages().iter().zip(positions.pages()).zip(velocities.pages()).enumerate() {
            let shapes = shapes.as_ref().map(|s| s.pages()[page]);
            for (row, ((&key, &p), &v)) in keys.iter().zip(*positions).zip(*velocities).enumerate() {
                let shape = shapes.map_or(usual, |s| s[row]);
                if !params.can_hold(shape.diameter) || shape.mass == 0 {
                    return Err(ResolverError::BadBody { key, shape });
                }
                let motion = G::load(p, v);
                let boxed = wake_boxes.iter().any(|b| b.contains(motion.pos));
                out.push(Body::new(key.0, motion, shape, boxed, params));
            }
        }
    }
    Ok(archetypes)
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
