//! Assemble the standalone level tools for the scheduled game.
use crate::{
    ecs::{ArchetypeStorage, Component, EntityBuilder, Revision, World},
    level::{
        geometry::Solid,
        index::Index,
        motion::{Motion, Scene},
        Body, Ground, LevelBox,
    },
    scheduler::{SimError, System, SystemError},
    Game, Key, Position, Velocity,
};
use rayon::prelude::*;

/// Default movement, also available to custom schedules. Include once in
/// place of free movement. Supply nearby level boxes as copies on a border.
pub fn movement() -> System {
    let mut owned = CachedIndex::default();
    let mut copies = CachedIndex::default();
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
            let scene = Scene::new(&owned.index).with_copies(&copies.index);
            for at in 0..world.archetypes_with(Position::id()).len() {
                let id = world.archetypes_with(Position::id())[at];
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
                store(storage, &results, |r| r.position)?;
                store(storage, &results, |r| r.velocity)?;
                store(storage, &results, |r| r.body)?;
            }
            Ok(())
        })
}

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

#[derive(Default)]
struct CachedIndex {
    revisions: Vec<(Revision, Revision)>,
    solids: Vec<Solid>,
    index: Index,
}
impl CachedIndex {
    pub fn refresh(&mut self, world: &World) -> Result<(), SystemError> {
        let ids = world.archetypes_with(LevelBox::id());
        if self.revisions.len() == ids.len()
            && ids.iter().zip(&self.revisions).all(|(&id, old)| {
                let storage = world.storage(id).unwrap();
                storage.column(LevelBox::id()).unwrap().revision() == old.0
                    && storage.column(Key::id()).unwrap().revision() == old.1
            })
        {
            return Ok(());
        }
        // Fewer than there are until the end: an error leaves it out of date.
        self.revisions.clear();
        self.solids.clear();
        for &id in ids {
            let storage = world.storage(id).unwrap();
            let column = storage.column(LevelBox::id())?;
            let key_column = storage.column(Key::id())?;
            let keys = key_column.pages_read_typed::<Key>()?;
            let boxes = column.pages_read_typed::<LevelBox>()?;
            for (keys, boxes) in keys.pages().iter().zip(boxes.pages().iter()) {
                let solids = &mut self.solids;
                solids.extend(keys.iter().zip(boxes).map(|(&k, &b)| Solid::new(k.0, b)));
            }
            self.revisions
                .push((column.revision(), key_column.revision()));
        }
        self.index.rebuild(self.solids.drain(..));
        Ok(())
    }
}
impl Game {
    /// Add an immovable solid to the default level. Its key identifies the support.
    pub fn spawn_box(&mut self, key: Key, shape: LevelBox) -> Result<(), SimError> {
        self.spawn(key, EntityBuilder::new().with(shape))
    }
    /// Start a sphere or upright capsule at its center, initially at rest.
    pub fn spawn_body(&mut self, key: Key, center: Position, body: Body) -> Result<(), SimError> {
        self.spawn(
            key,
            EntityBuilder::new()
                .with(center)
                .with(Velocity::default())
                .with(body),
        )
    }
    /// Last completed tick’s walkable support, if any.
    pub fn ground(&self, key: Key) -> Option<Ground<Key>> {
        let floor = self.get::<Body>(key)?.ground()?;
        Some(Ground {
            body: Key(floor.body),
            normal: floor.normal,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::geometry::Bounds;
    use crate::units::UNITS_PER_METER;
    use glam::DVec3;

    #[test]
    fn a_static_tree_is_reused_and_only_intersecting_leaves_reach_the_solver() {
        let mut w = World::new();
        for i in 0..1000 {
            let shape = LevelBox::meters([2. * i as f64, 0., 0.], [1.; 3]).unwrap();
            w.spawn(EntityBuilder::new().with(Key(i)).with(shape))
                .unwrap();
        }
        let mut tree = CachedIndex::default();
        tree.refresh(&w).unwrap();
        // Nothing changed, so an emptied tree is not filled again.
        let full = std::mem::take(&mut tree.index);
        tree.refresh(&w).unwrap();
        let mut found = 0;
        tree.index.visit(full.bounds(), |_| found += 1);
        assert_eq!(found, 0);
        tree.index = full;
        let mut hits = Vec::new();
        let area = |x| Bounds {
            lo: DVec3::new(x * UNITS_PER_METER as f64, 0., 0.),
            hi: DVec3::new(x * UNITS_PER_METER as f64, 0., 0.),
        };
        tree.index.visit(area(1001.), |b| hits.push(b.id()));
        assert!(hits.is_empty());
        tree.index.visit(area(1000.), |b| hits.push(b.id()));
        assert_eq!(hits, [500]);
    }
}
