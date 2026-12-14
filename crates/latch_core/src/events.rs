//! One successful tick's output. Never used as a reward ledger or a replay input.
use crate::{
    scheduler::{AccessError, Chunk, Simulation},
    Key,
};
use std::any::Any;

/// Use a stable, namespaced kind, independent of component numbers and type names.
pub trait Event: Copy + Send + Sync + 'static {
    const KIND: &'static str;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId {
    pub tick: u64,
    pub entity: Key,
    pub kind: &'static str,
    pub occurrence: u32,
}

pub struct Occurred {
    pub id: EventId,
    system: usize,
    data: Box<dyn Any + Send + Sync>,
    confirm: Option<fn(&Simulation, Key) -> bool>,
}
impl Occurred {
    pub fn get<E: Event>(&self) -> Option<&E> {
        self.data.downcast_ref()
    }
}

impl Chunk<'_> {
    /// Record what happened to this row. Multiple calls have distinct identities.
    pub fn emit<E: Event>(&self, row: usize, event: E) -> Result<(), AccessError> {
        self.emit_if(row, event, None)
    }

    // For transitions whose outcome depends on the final contact pass.
    pub(crate) fn emit_if<E: Event>(
        &self,
        row: usize,
        event: E,
        confirm: Option<fn(&Simulation, Key) -> bool>,
    ) -> Result<(), AccessError> {
        let entity = *self
            .keys()?
            .get(row)
            .ok_or_else(|| AccessError::RowOutOfChunk {
                system: self.system.name.clone(),
                row,
                len: self.len,
            })?;
        self.events.borrow_mut().push(Occurred {
            id: EventId {
                tick: self.info().tick,
                entity,
                kind: E::KIND,
                occurrence: 0,
            },
            system: self.system_index,
            data: Box::new(event),
            confirm,
        });
        Ok(())
    }
}

pub(crate) fn finish(events: &mut Vec<Occurred>, state: &Simulation) {
    events.retain(|e| e.confirm.is_none_or(|test| test(state, e.id.entity)));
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
