//! Copy grains out of a world, with their keys.

use super::body::Body;
use crate::collision::{BoxWalls, GrainComponents, ResolverError, SphereParams};
use crate::ecs::{ArchetypeId, Component, World};
use crate::scheduler::Key;

/// Append every grain in `world`'s current buffer to `out`, whatever other
/// components it has. Returns each archetype with the index of its first
/// grain in `out`; its rows follow in storage order.
pub(crate) fn gather_bodies<G: GrainComponents>(
    world: &World,
    params: &SphereParams,
    wake_boxes: &[BoxWalls],
    out: &mut Vec<Body>,
) -> Result<Vec<(ArchetypeId, usize)>, ResolverError> {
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
        archetypes.push((archetype, out.len()));
        for ((keys, positions), velocities) in keys.pages().iter().zip(positions.pages()).zip(velocities.pages()) {
            out.extend(keys.iter().zip(*positions).zip(*velocities).map(|((key, &p), &v)| {
                let motion = G::load(p, v);
                let boxed = wake_boxes.iter().any(|b| b.contains(motion.pos));
                Body::new(key.0, motion, boxed, params)
            }));
        }
    }
    Ok(archetypes)
}
