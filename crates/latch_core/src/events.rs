//! One successful tick's output. Never used as a reward ledger or a replay input.
use crate::{
    scheduler::{AccessError, Chunk, Simulation},
    Key,
};
use std::{any::Any, sync::Arc};

/// Use a stable, namespaced kind, independent of component numbers and type names.
pub trait Event: Copy + Send + Sync + 'static {
    const KIND: &'static str;
    /// Who receives personal feedback when the emitting entity is an item?
    fn subject(&self, entity: Key) -> Key {
        entity
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId {
    pub tick: u64,
    pub entity: Key,
    pub kind: &'static str,
    pub occurrence: u32,
}

/// A copy shares the event value: it costs one reference count.
#[derive(Clone)]
pub struct Occurred {
    pub id: EventId,
    system: usize,
    data: Payload,
}

// A falling row proposes an impact on every tick until contact. Keep the
// candidate in the tile's event vector, without allocating a box per actor.
#[derive(Clone)]
enum Payload {
    Landing(crate::feedback::Landed),
    Other(Arc<dyn Any + Send + Sync>),
}
impl Occurred {
    pub(crate) fn new<E: Event>(tick: u64, entity: Key, system: usize, event: E) -> Self {
        Self {
            id: EventId {
                tick,
                entity,
                kind: E::KIND,
                occurrence: 0,
            },
            system,
            data: Payload::Other(Arc::new(event)),
        }
    }
    pub fn payload(&self) -> &dyn Any {
        match &self.data {
            Payload::Landing(landing) => landing,
            Payload::Other(event) => event.as_ref(),
        }
    }
    pub fn get<E: Event>(&self) -> Option<&E> {
        self.payload().downcast_ref()
    }
}

impl Chunk<'_> {
    /// Record what happened to this row. Multiple calls have distinct identities.
    pub fn emit<E: Event>(&self, row: usize, event: E) -> Result<(), AccessError> {
        let entity = self.event_key(row)?;
        self.events.borrow_mut().push(Occurred::new(
            self.info().tick,
            entity,
            self.system_index,
            event,
        ));
        Ok(())
    }
    pub(crate) fn landing(
        &self,
        row: usize,
        landing: crate::feedback::Landed,
    ) -> Result<(), AccessError> {
        let entity = self.event_key(row)?;
        self.events.borrow_mut().push(Occurred {
            id: EventId {
                tick: self.info().tick,
                entity,
                kind: crate::feedback::Landed::KIND,
                occurrence: 0,
            },
            system: self.system_index,
            data: Payload::Landing(landing),
        });
        Ok(())
    }
    fn event_key(&self, row: usize) -> Result<Key, AccessError> {
        self.keys()?
            .get(row)
            .copied()
            .ok_or_else(|| AccessError::RowOutOfChunk {
                system: self.system.name.clone(),
                row,
                len: self.len,
            })
    }
}

pub(crate) fn finish(events: &mut Vec<Occurred>, state: &Simulation) {
    events.retain(|event| {
        !matches!(event.data, Payload::Landing(_))
            || state
                .get::<crate::Body>(event.id.entity)
                .is_some_and(|body| body.is_supported())
    });
    // Each (system, entity) belongs to one tile. Stable sort preserves its call order.
    events.sort_by_key(|e| (e.id.entity, e.id.kind, e.system));
    let mut last = None;
    for e in events {
        let pair = (e.id.entity, e.id.kind);
        if let Some((prev, n)) = last {
            if prev == pair {
                e.id.occurrence = n + 1;
            }
        }
        last = Some((pair, e.id.occurrence));
    }
}
