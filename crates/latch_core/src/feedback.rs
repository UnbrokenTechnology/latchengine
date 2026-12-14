//! Standard facts and a simple one-shot reward per pickup.
use crate::{
    character::FallReturn,
    ecs::{Component, EntityBuilder},
    events::Event,
    scheduler::{AccessError, Chunk, Simulation, System},
    Body, Key, Position,
};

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
}

pub(crate) fn motion(
    rows: &Chunk<'_>,
    i: usize,
    jumped: bool,
    supported: bool,
    vy: i32,
    gravity: i32,
) -> Result<(), AccessError> {
    if jumped {
        rows.emit(i, Jumped)?;
    }
    if !supported && vy < 0 {
        rows.emit_if(
            i,
            Landed {
                impact: gravity.saturating_sub(vy),
            },
            Some(|s, k| s.get::<Body>(k).is_some_and(|b| b.is_supported())),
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
            for (i, (rule, &from)) in rows
                .read::<FallReturn>()?
                .iter()
                .zip(rows.read::<Position>()?)
                .enumerate()
            {
                if rule.pending(from) {
                    rows.emit(i, FellOut { from })?;
                    rows.emit(i, Returned)?;
                }
            }
            Ok(())
        })
}

/// Each claimed item is its own score entry. No contention over a shared counter.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Pickup {
    pub collector: Key,
    pub points: u32,
    awarded: u32,
}
crate::define_component!(Pickup, "latch.Pickup");
impl Pickup {
    pub fn for_actor(collector: Key) -> Self {
        Self {
            collector,
            points: 1,
            awarded: 0,
        }
    }
    pub fn at(self, p: Position) -> EntityBuilder {
        EntityBuilder::new().with(p).with(self)
    }
    pub fn collected(self) -> bool {
        self.awarded != 0
    }
}

/// Check overlap at tick entry, before either actor moves. Each item is owned
/// by one collector. Award and notify on the same tick, including after restore.
pub fn pickups() -> System {
    System::new("pickups")
        .writes::<Pickup>()
        .reads::<Position>()
        .looks_up::<Position>()
        .each(|rows| {
            for (i, (item, &p)) in rows
                .write::<Pickup>()?
                .iter_mut()
                .zip(rows.read::<Position>()?)
                .enumerate()
            {
                if item.collected() || item.points == 0 {
                    continue;
                }
                let Some(actor) = rows.lookup::<Position>(item.collector)? else {
                    continue;
                };
                let square = |a: i32, b: i32| (i128::from(a) - i128::from(b)).pow(2);
                if square(p.x, actor.x) + square(p.y, actor.y) + square(p.z, actor.z)
                    <= i128::from(crate::units::UNITS_PER_METRE * 9 / 10).pow(2)
                {
                    item.awarded = item.points;
                    rows.emit(
                        i,
                        Collected {
                            collector: item.collector,
                            points: item.points,
                        },
                    )?;
                }
            }
            Ok(())
        })
}
impl Simulation {
    pub fn score(&self, collector: Key) -> u64 {
        let mut sum = 0;
        let world = self.world();
        for &id in world.archetypes_with(Pickup::id()) {
            let storage = world.storage(id).unwrap();
            let items = storage.column(Pickup::id()).unwrap();
            for i in 0..items.page_count() {
                for item in items
                    .slice_read_typed::<Pickup>(items.page_range(i))
                    .unwrap()
                {
                    if item.collector == collector {
                        sum += u64::from(item.awarded);
                    }
                }
            }
        }
        sum
    }
}
