//! The view a row system gets: one tile of owned rows of one archetype.

use super::command::Commands;
use super::compiled_system::CompiledSystem;
use super::key_index::KeyedWorld;
use super::{AccessError, Key, RandomStream, Rolls, TickInfo};
use crate::ecs::query::{QueryView, QueryViews};
use crate::ecs::{ArchetypeStorage, ColumnError, Component, ComponentId, EntityBuilder};
use std::cell::Cell;
use std::ptr::NonNull;
use std::sync::{Mutex, MutexGuard};
use std::{mem, slice};

/// One tile of rows (at most one page) of one archetype, all owned by this
/// server. Typed views are fetched once per chunk, so the per-row loop is
/// plain slice code: no lookups, no dynamic calls.
pub struct Chunk<'a> {
    pub(crate) system: &'a CompiledSystem,
    pub(crate) system_index: usize,
    pub(crate) events: std::cell::RefCell<Vec<crate::events::Occurred>>,
    pub(crate) info: &'a TickInfo,
    pub(crate) storage: &'a ArchetypeStorage,
    pub(crate) page: usize,
    pub(crate) start: usize,
    pub(crate) len: usize,
    pub(crate) owned: KeyedWorld<'a>,
    pub(crate) ghosts: KeyedWorld<'a>,
    pub(crate) views: &'a QueryViews,
    pub(crate) commands: &'a Mutex<Commands>,
    /// Bit `i` set: the write view of `system.writes[i]` was taken.
    pub(crate) taken: Cell<u64>,
}

impl<'a> Chunk<'a> {
    /// Number of rows in this chunk.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The tick being computed and the seed.
    #[inline]
    pub fn info(&self) -> &TickInfo {
        self.info
    }

    /// Random numbers from stream `S` in this tick. `S` must be declared
    /// with `rolls`; take it once per chunk.
    pub fn rolls<S: RandomStream>(&self) -> Result<Rolls, AccessError> {
        Rolls::declared::<S>(&self.system.name, &self.system.streams, self.info)
    }

    /// Stable key of each row.
    pub fn keys(&self) -> Result<&'a [Key], AccessError> {
        self.current::<Key>(Key::id())
    }

    /// Value of `T` at the start of this system's stage, one per row. `T`
    /// must be declared as read or written.
    pub fn read<T: Component>(&self) -> Result<&'a [T], AccessError> {
        let id = T::id();
        if !self.system.reads.contains(&id) && !self.system.writes.contains(&id) {
            return Err(AccessError::UndeclaredRead {
                system: self.system.name.clone(),
                component: id,
            });
        }
        self.current::<T>(id)
    }

    /// The new value of `T`, one per row, starting as the current value.
    /// `T` must be declared as written; take it once per chunk.
    #[allow(clippy::mut_from_ref)]
    pub fn write<T: Component>(&self) -> Result<&'a mut [T], AccessError> {
        let id = T::id();
        let name = || self.system.name.clone();
        let Some(slot) = self.system.writes.iter().position(|&w| w == id) else {
            return Err(AccessError::UndeclaredWrite {
                system: name(),
                component: id,
            });
        };
        let bit = 1u64 << slot;
        if self.taken.get() & bit != 0 {
            return Err(AccessError::WriteTakenTwice {
                system: name(),
                component: id,
            });
        }
        let page = self.page_of::<T>(id)?;
        self.taken.set(self.taken.get() | bit);
        // SAFETY: the stage runner gives each (archetype, written column,
        // row) to exactly one chunk per stage (one writer per component per
        // stage is checked when the schedule is built, tiles do not
        // overlap), nobody reads the next buffer during the stage, the page
        // holds `start + len` rows (checked in `page_of`), `T` has the
        // column's size and alignment (checked in `page_of`), and `taken` hands
        // the view out once.
        Ok(unsafe {
            slice::from_raw_parts_mut(
                page.nxt.as_ptr().add(self.start * page.stride).cast::<T>(),
                self.len,
            )
        })
    }

    /// Current value of `T` on another entity, by key: an owned entity or
    /// a border copy. `None` if this server has no such entity or it has no
    /// `T`. `T` must be declared with `looks_up`.
    pub fn lookup<T: Component>(&self, key: Key) -> Result<Option<&'a T>, AccessError> {
        let id = T::id();
        if !self.system.lookups.contains(&id) {
            return Err(AccessError::UndeclaredLookup {
                system: self.system.name.clone(),
                component: id,
            });
        }
        let column = |source| AccessError::Column {
            system: self.system.name.clone(),
            source,
        };
        match self.owned.get::<T>(key).map_err(column)? {
            Some(value) => Ok(Some(value)),
            None => self.ghosts.get::<T>(key).map_err(column),
        }
    }

    /// This tick's view `V` of component `T`, declared with `queries`:
    ///
    /// ```ignore
    /// let grid = chunk.query::<Position, SpatialGrid>()?;
    /// grid.for_each_near(position, radius, |near| neighbors += 1);
    /// ```
    ///
    /// It shows all entities, border copies included, as they were at the
    /// start of the tick.
    pub fn query<T: Component, V: QueryView<T>>(&self) -> Result<&'a V, AccessError> {
        super::query_access::declared::<T, V>(&self.system.name, &self.system.queries, self.views)
    }

    /// Despawn the entity at `row` of this chunk at the end of the tick.
    pub fn despawn(&self, row: usize) -> Result<(), AccessError> {
        let keys = self.keys()?;
        let key = *keys.get(row).ok_or_else(|| AccessError::RowOutOfChunk {
            system: self.system.name.clone(),
            row,
            len: self.len,
        })?;
        self.commands().despawns.push(key);
        Ok(())
    }

    /// Spawn an entity with `key` at the end of the tick; it first runs in
    /// the next tick. Use [`Key::derive`] for keys that do not depend on
    /// which server spawns.
    ///
    /// A body wider than the [limits](crate::ecs::query::WorldLimits) of the
    /// game's world is refused.
    pub fn spawn(&self, key: Key, builder: EntityBuilder) -> Result<(), AccessError> {
        check_width(self.views, key, &builder)?;
        let builder = builder.with(key);
        self.commands().spawns.push(key, builder.components());
        Ok(())
    }

    fn commands(&self) -> MutexGuard<'_, Commands> {
        self.commands.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn current<T: Component>(&self, id: ComponentId) -> Result<&'a [T], AccessError> {
        let page = self.page_of::<T>(id)?;
        // SAFETY: the current buffer is not written during a stage, the page
        // holds `start + len` rows and `T` matches the column (`page_of`).
        Ok(unsafe {
            slice::from_raw_parts(
                page.cur.as_ptr().add(self.start * page.stride).cast::<T>(),
                self.len,
            )
        })
    }

    /// Column `id` on this chunk's page; checks that the page holds the
    /// chunk's rows and that `T` has the column's size and alignment.
    fn page_of<T>(&self, id: ComponentId) -> Result<PagePtrs, AccessError> {
        let err = |source| AccessError::Column {
            system: self.system.name.clone(),
            source,
        };
        let column = self
            .storage
            .column(id)
            .map_err(|_| err(ColumnError::IndexOutOfBounds { index: 0, len: 0 }))?;
        let (cur, nxt, rows) = column.page_ptrs(self.page).ok_or_else(|| {
            err(ColumnError::IndexOutOfBounds {
                index: self.page,
                len: column.page_count(),
            })
        })?;
        if self.start + self.len > rows {
            return Err(err(ColumnError::RangeOutOfBounds {
                start: self.start,
                end: self.start + self.len,
                len: rows,
            }));
        }
        let (stride, align) = (column.stride(), column.align());
        if mem::size_of::<T>() != stride || mem::align_of::<T>() != align {
            return Err(err(ColumnError::TypeMismatch {
                expected_stride: stride,
                expected_align: align,
                actual_stride: mem::size_of::<T>(),
                actual_align: mem::align_of::<T>(),
            }));
        }
        Ok(PagePtrs { cur, nxt, stride })
    }
}

/// Is the body of a new entity as wide as the game said at most?
pub(super) fn check_width(
    views: &QueryViews,
    key: Key,
    builder: &EntityBuilder,
) -> Result<(), AccessError> {
    let Some(limits) = views.limits() else {
        return Ok(());
    };
    match limits.too_wide(builder.components()) {
        Some(width) => Err(AccessError::BodyTooWide {
            key,
            width,
            widest: limits.widest_body.into(),
        }),
        None => Ok(()),
    }
}

struct PagePtrs {
    cur: NonNull<u8>,
    nxt: NonNull<u8>,
    stride: usize,
}
