use super::{index::Index, motion::Scene, Body, LevelBox};
use crate::{
    ecs::{ArchetypeStorage, Component},
    scheduler::{System, SystemError},
    Key, Position, Velocity,
};
use rayon::prelude::*;

/// Default movement, also available to custom schedules. Include once in
/// place of free movement. Supply nearby level boxes as copies on a border.
pub fn movement() -> System {
    let mut owned = Index::default();
    let mut copies = Index::default();
    let mut results = Vec::new();
    System::new("movement")
        .writes::<Position>()
        .writes::<Velocity>()
        .writes::<Body>()
        .looks_up::<Key>()
        .looks_up::<LevelBox>()
        .run_world_with_copies(move |world, ghosts, _| {
            if world
                .archetypes_with(Body::id())
                .iter()
                .any(|&id| world.storage(id).is_some_and(|s| !s.is_empty()))
            {
                owned.refresh(world)?;
                copies.refresh(ghosts)?;
            }
            let scene = Scene(&owned, &copies);
            for id in world.archetypes_with(Position::id()).to_vec() {
                let storage = world.storage_mut(id).unwrap();
                if storage.is_empty() || storage.column(Velocity::id()).is_err() {
                    continue;
                }
                if storage.column(Body::id()).is_err() {
                    free_motion(storage)?;
                    continue;
                }
                let positions = storage
                    .column(Position::id())?
                    .pages_read_typed::<Position>()?;
                let velocities = storage
                    .column(Velocity::id())?
                    .pages_read_typed::<Velocity>()?;
                let bodies = storage.column(Body::id())?.pages_read_typed::<Body>()?;
                (0..storage.entity_count())
                    .into_par_iter()
                    .map(|i| {
                        scene.advance(
                            *positions.get(i).unwrap(),
                            *velocities.get(i).unwrap(),
                            *bodies.get(i).unwrap(),
                        )
                    })
                    .collect_into_vec(&mut results);
                store(storage, &results, |r| r.0)?;
                store(storage, &results, |r| r.1)?;
                store(storage, &results, |r| r.2)?;
            }
            Ok(())
        })
}

type Motion = (Position, Velocity, Body);
fn store<T: Component + Copy>(
    s: &mut ArchetypeStorage,
    out: &[Motion],
    value: impl Fn(&Motion) -> T,
) -> Result<(), SystemError> {
    for tile in s
        .column_mut(T::id())?
        .pages_write_typed::<T>()?
        .into_tiles(4096)
    {
        for (row, m) in tile.rows.iter_mut().zip(&out[tile.start..]) {
            *row = value(m);
        }
    }
    Ok(())
}

fn free_motion(s: &mut ArchetypeStorage) -> Result<(), SystemError> {
    let (positions, velocities) = s.columns_mut_pair(Position::id(), Velocity::id())?;
    let velocities = velocities.pages_read_typed::<Velocity>()?;
    for tile in positions.pages_write_typed::<Position>()?.into_tiles(4096) {
        for (i, p) in tile.rows.iter_mut().enumerate() {
            let v = velocities.get(tile.start + i).unwrap();
            p.x = p.x.saturating_add(v.x);
            p.y = p.y.saturating_add(v.y);
            p.z = p.z.saturating_add(v.z);
        }
    }
    Ok(())
}
