//! One successful tick's output. Never used as a reward ledger or a replay input.
use crate::{
    scheduler::{AccessError, Chunk, Simulation},
    Key,
};
use std::{any::Any, mem::MaybeUninit};

mod large;
use large::Large;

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

/// Small event values (32 bytes) are kept inside; larger ones are shared by
/// every copy, in memory that is used again.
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
    Small(Small),
    Large(Large),
}

type Room = [MaybeUninit<u64>; 4];

/// Any small event, kept in place: nothing is allocated for it.
#[derive(Clone, Copy)]
struct Small {
    /// Holds a value of the type `read` was made for.
    room: Room,
    read: fn(&Room) -> &(dyn Any + Send + Sync),
}
impl Small {
    fn new<E: Event>(event: E) -> Option<Self> {
        if size_of::<E>() > size_of::<Room>() || align_of::<E>() > align_of::<Room>() {
            return None;
        }
        let mut room: Room = [MaybeUninit::uninit(); 4];
        // SAFETY: `room` is large enough and aligned for an `E` (checked
        // above). `E: Copy`, so there is nothing to drop and the bytes may
        // be copied with `Small`.
        unsafe { room.as_mut_ptr().cast::<E>().write(event) };
        Some(Self {
            room,
            read: |room| {
                // SAFETY: only called with the room of the same `Small`,
                // which holds an `E` (written above).
                unsafe { &*room.as_ptr().cast::<E>() }
            },
        })
    }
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
            data: match Small::new(event) {
                Some(small) => Payload::Small(small),
                None => Payload::Large(Large::new(event)),
            },
        }
    }
    pub fn payload(&self) -> &dyn Any {
        match &self.data {
            Payload::Landing(landing) => landing,
            Payload::Small(small) => (small.read)(&small.room),
            Payload::Large(event) => event.get(),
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
    // Each (system, entity) belongs to one tile, which emitted in call order:
    // the place in the list keeps it.
    for (place, e) in events.iter_mut().enumerate() {
        e.id.occurrence = place as u32;
    }
    events.sort_unstable_by_key(|e| (e.id.entity, e.id.kind, e.system, e.id.occurrence));
    let mut last = None;
    for e in events {
        let pair = (e.id.entity, e.id.kind);
        e.id.occurrence = match last {
            Some((prev, n)) if prev == pair => n + 1,
            _ => 0,
        };
        last = Some((pair, e.id.occurrence));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Of<const N: usize>([u8; N]);
    impl<const N: usize> Event for Of<N> {
        const KIND: &'static str = "events.Of";
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    #[repr(align(16))]
    struct Wide(u8);
    impl Event for Wide {
        const KIND: &'static str = "events.Wide";
    }

    fn comes_back<E: Event + PartialEq + std::fmt::Debug>(event: E) {
        let occurred = Occurred::new(1, Key(2), 3, event);
        let copy = occurred.clone();
        drop(occurred);
        assert_eq!(copy.payload().downcast_ref::<E>(), Some(&event));
        assert!(!copy.payload().is::<u8>());
    }

    #[test]
    fn events_of_any_size_come_back_whole() {
        comes_back(Of([]));
        comes_back(Of([1, 2, 3]));
        comes_back(Of([7; 32]));
        comes_back(Of([8; 33]));
        comes_back(Of([9; 500]));
        comes_back(Wide(5));
    }
}
