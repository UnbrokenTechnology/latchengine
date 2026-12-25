//! Standard facts and a simple one-shot reward per pickup.
use crate::{
    character::FallReturn,
    ecs::{ArchetypeId, Component, EntityBuilder, World},
    events::Event,
    level::{
        geometry::{Bounds, Solid},
        index::Index,
        LevelBox,
    },
    scheduler::{AccessError, Chunk, Simulation, System, SystemError},
    units::UNITS_PER_METRE,
    Key, Position,
};
use glam::DVec3;

#[derive(Clone, Copy, Debug)]
pub struct Jumped;
impl Event for Jumped {
    const KIND: &'static str = "latch.jumped";
}
#[derive(Clone, Copy, Debug)]
pub struct Landed {
    /// Downward speed immediately before the sweep, including this tick's gravity.
    pub impact: i32,
}
impl Landed {
    pub fn metres_per_second(self) -> f32 {
        self.impact as f32 / crate::units::UNITS_PER_MPS as f32
    }
}
impl Event for Landed {
    const KIND: &'static str = "latch.landed";
}
#[derive(Clone, Copy, Debug)]
pub struct FellOut {
    pub from: Position,
}
impl Event for FellOut {
    const KIND: &'static str = "latch.fell_out";
}
#[derive(Clone, Copy, Debug)]
pub struct Returned;
impl Event for Returned {
    const KIND: &'static str = "latch.returned";
}
#[derive(Clone, Copy, Debug)]
pub struct Collected {
    pub collector: Key,
    pub points: u32,
}
impl Event for Collected {
    const KIND: &'static str = "latch.collected";
    fn subject(&self, _: Key) -> Key {
        self.collector
    }
}

pub(crate) fn motion(
    rows: &Chunk<'_>,
    row: usize,
    jumped: bool,
    supported: bool,
    vertical_speed: i32,
    gravity: i32,
) -> Result<(), AccessError> {
    if jumped {
        rows.emit(row, Jumped)?;
    }
    if !supported && vertical_speed < 0 {
        rows.landing(
            row,
            Landed {
                impact: gravity.saturating_sub(vertical_speed),
            },
        )?;
    }
    Ok(())
}

/// Observe the same pending return as the reset system, before it writes.
pub fn returns() -> System {
    System::new("return events")
        .reads::<FallReturn>()
        .reads::<Position>()
        .each(|rows| {
            for (row, (rule, &from)) in rows
                .read::<FallReturn>()?
                .iter()
                .zip(rows.read::<Position>()?)
                .enumerate()
            {
                if rule.pending(from) {
                    rows.emit(row, FellOut { from })?;
                    rows.emit(row, Returned)?;
                }
            }
            Ok(())
        })
}

/// A saved points total. Attaching a Score opts an actor into collection.
#[repr(transparent)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Score(pub u64);
crate::define_component!(Score { 0 }, "latch.Score");
impl Score {
    pub fn add(&mut self, points: u32) {
        self.0 = self.0.saturating_add(u64::from(points));
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct Pickup {
    pub points: u32,
}
crate::define_component!(Pickup { points }, "latch.Pickup");
impl Pickup {
    pub fn at(self, position: Position) -> EntityBuilder {
        EntityBuilder::new().with(position).with(self)
    }
}
impl Simulation {
    pub fn score(&self, collector: Key) -> u64 {
        self.get::<Score>(collector).unwrap_or_default().0
    }
}

const REACH: i32 = UNITS_PER_METRE * 9 / 10; // 0.9 metres between centres

struct Collector {
    key: Key,
    position: Position,
    storage: ArchetypeId,
    row: usize,
    award: u64,
}

fn visit<T: Component + Copy>(
    world: &World,
    mut visit: impl FnMut(ArchetypeId, usize, Key, Position, T),
) -> Result<(), SystemError> {
    for &storage_id in world.archetypes_with(T::id()) {
        let storage = world.storage(storage_id).unwrap();
        let Ok(positions) = storage.column(Position::id()) else {
            continue;
        };
        let keys = storage.column(Key::id())?;
        let values = storage.column(T::id())?;
        for page in 0..values.page_count() {
            let range = values.page_range(page);
            let first = range.start;
            let keys = keys.slice_read_typed::<Key>(range.clone())?;
            let positions = positions.slice_read_typed::<Position>(range.clone())?;
            for (offset, &value) in values.slice_read_typed::<T>(range)?.iter().enumerate() {
                visit(
                    storage_id,
                    first + offset,
                    keys[offset],
                    positions[offset],
                    value,
                );
            }
        }
    }
    Ok(())
}

/// Index owned collectors at tick entry. The level tree only selects candidates.
/// The exact decision uses integer squared distance, then stable key.
pub fn pickups() -> System {
    let mut collectors = Vec::new();
    let mut index = Index::default();
    System::new("pickups")
        .reads::<Pickup>()
        .reads::<Position>()
        .reads::<Key>()
        .writes::<Score>()
        .run_world_with_output(move |world, _, output| {
            if !world
                .archetypes_with(Pickup::id())
                .iter()
                .any(|&id| world.storage(id).is_some_and(|storage| !storage.is_empty()))
            {
                return Ok(());
            }
            collectors.clear();
            visit::<Score>(world, |storage, row, key, position, _| {
                collectors.push(Collector {
                    key,
                    position,
                    storage,
                    row,
                    award: 0,
                })
            })?;
            if collectors.is_empty() {
                return Ok(());
            }
            let diameter = 2. * f64::from(REACH) / f64::from(UNITS_PER_METRE);
            index.rebuild(collectors.iter().enumerate().map(|(slot, actor)| {
                let position = actor.position;
                let centre = [position.x, position.y, position.z]
                    .map(|axis| f64::from(axis) / f64::from(UNITS_PER_METRE));
                Solid::new(
                    slot as u64,
                    LevelBox::metres(centre, [diameter; 3])
                        .expect("integer position and positive reach"),
                )
            }));
            visit::<Pickup>(world, |_, _, item, position, pickup| {
                let point = DVec3::new(position.x.into(), position.y.into(), position.z.into());
                let mut nearest = None;
                index.visit(
                    Bounds {
                        lo: point,
                        hi: point,
                    },
                    |candidate| {
                        let slot = candidate.id() as usize;
                        let actor = &collectors[slot];
                        let square =
                            |left: i32, right: i32| (i64::from(left) - i64::from(right)).pow(2);
                        let distance = square(position.x, actor.position.x)
                            + square(position.y, actor.position.y)
                            + square(position.z, actor.position.z);
                        let rank = (distance, actor.key, slot);
                        if distance <= i64::from(REACH).pow(2)
                            && nearest.is_none_or(|best| rank < best)
                        {
                            nearest = Some(rank);
                        }
                    },
                );
                if let Some((_, collector, slot)) = nearest {
                    collectors[slot].award = collectors[slot]
                        .award
                        .saturating_add(u64::from(pickup.points));
                    output.emit(
                        item,
                        Collected {
                            collector,
                            points: pickup.points,
                        },
                    );
                    output.despawn(item);
                }
            })?;
            for actor in collectors.iter().filter(|actor| actor.award > 0) {
                let scores = world
                    .storage_mut(actor.storage)
                    .unwrap()
                    .column_mut(Score::id())?;
                let score = &mut scores.slice_write_typed::<Score>(actor.row..actor.row + 1)?[0];
                score.0 = score.0.saturating_add(actor.award);
            }
            Ok(())
        })
}
