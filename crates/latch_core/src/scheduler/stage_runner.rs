//! Running one stage: copy, plan tiles, run them, swap.
//!
//! Safety model. During a stage the current buffer of every column is only
//! read. The next buffer of a column is written only for the (archetype,
//! column) pairs one system of the stage writes; the schedule guarantees one
//! writer per component per stage, and the tiles of one system cover each
//! row once. So every byte of a next buffer has at most one writer and no
//! reader during the stage. The stage ends by swapping exactly those pairs.

use super::chunk::Chunk;
use super::command::Command;
use super::compiled_system::CompiledSystem;
use super::key_index::KeyedWorld;
use super::schedule::Stage;
use super::system::SystemCode;
use super::{AccessError, Key, TickInfo};
use crate::ecs::{ArchetypeId, ArchetypeStorage, ComponentId, World};
use rayon::prelude::*;
use std::cell::Cell;
use std::ptr;
use std::sync::Mutex;

/// One tile: rows `start..start + len` of one page of one archetype, for
/// one row system.
pub(crate) struct WorkItem {
    system: usize,
    archetype: ArchetypeId,
    page: usize,
    start: usize,
    len: usize,
}

/// What every tile of a stage shares.
pub(crate) struct StageShared<'a> {
    pub systems: &'a [CompiledSystem],
    pub info: &'a TickInfo,
    pub owned: KeyedWorld<'a>,
    pub ghosts: KeyedWorld<'a>,
    pub views: &'a crate::ecs::query::QueryViews,
    pub commands: &'a Mutex<Vec<Command>>,
    pub events: &'a Mutex<Vec<crate::events::Occurred>>,
}

/// A page copy from current to next buffer, as addresses (raw pointers are
/// not `Send`).
pub(crate) struct PageCopy {
    cur: usize,
    nxt: usize,
    bytes: usize,
}

/// Make the next buffer of every column a world system writes equal to the
/// current one, and note the pairs to swap at the end of the stage.
pub(crate) fn prepare_world_system(
    world: &World,
    system: &CompiledSystem,
    swaps: &mut Vec<(ArchetypeId, ComponentId)>,
    copies: &mut Vec<PageCopy>,
) {
    copies.clear();
    for &component in &system.writes {
        for &archetype in world.archetypes_with(component) {
            let Some(storage) = world.storage(archetype) else {
                continue;
            };
            let Ok(column) = storage.column(component) else {
                continue;
            };
            swaps.push((archetype, component));
            for page in 0..column.page_count() {
                if let Some((cur, nxt, rows)) = column.page_ptrs(page) {
                    copies.push(PageCopy {
                        cur: cur.as_ptr() as usize,
                        nxt: nxt.as_ptr() as usize,
                        bytes: rows * column.stride(),
                    });
                }
            }
        }
    }
    // SAFETY: each copy is one whole page of one column, current to next,
    // within the page's rows; no system runs while this happens and pages
    // of different (archetype, column) pairs never overlap.
    copies.par_iter().for_each(|c| unsafe {
        ptr::copy_nonoverlapping(c.cur as *const u8, c.nxt as *mut u8, c.bytes);
    });
}

/// Tiles of every row system of `stage`, in (system, archetype, page,
/// row) order, into `items`. Notes the written pairs in `swaps`.
pub(crate) fn plan_tiles(
    world: &World,
    systems: &[CompiledSystem],
    stage: &Stage,
    tile_bytes: usize,
    swaps: &mut Vec<(ArchetypeId, ComponentId)>,
    items: &mut Vec<WorkItem>,
) {
    items.clear();
    for &index in &stage.row_systems {
        let system = &systems[index];
        for (archetype, storage) in world.archetypes() {
            if storage.is_empty() {
                continue;
            }
            let layout = &storage.plan().layout;
            if !system.filter.iter().all(|&c| layout.contains(c)) {
                continue;
            }
            for &component in &system.writes {
                swaps.push((archetype, component));
            }
            let tile = tile_rows(storage, system, tile_bytes);
            let rows_per_page = storage.rows_per_page();
            let rows = storage.entity_count();
            let mut page_start = 0;
            let mut page = 0;
            while page_start < rows {
                let page_rows = (rows - page_start).min(rows_per_page);
                let mut start = 0;
                while start < page_rows {
                    let len = tile.min(page_rows - start);
                    items.push(WorkItem {
                        system: index,
                        archetype,
                        page,
                        start,
                        len,
                    });
                    start += len;
                }
                page_start += rows_per_page;
                page += 1;
            }
        }
    }
}

/// Rows per tile: what fits `tile_bytes` of the columns the system touches
/// (both buffers of written ones), a power of two, at least 64.
fn tile_rows(storage: &ArchetypeStorage, system: &CompiledSystem, tile_bytes: usize) -> usize {
    let stride = |c: ComponentId| storage.column(c).map(|col| col.stride()).unwrap_or(0);
    let bytes: usize = std::mem::size_of::<Key>()
        + system.filter.iter().map(|&c| stride(c)).sum::<usize>()
        + system.writes.iter().map(|&c| stride(c)).sum::<usize>();
    let rows = (tile_bytes / bytes.max(1)).max(64);
    let rows = 1usize << (usize::BITS - 1 - rows.leading_zeros());
    rows.min(storage.rows_per_page())
}

thread_local! {
    /// The empty list for the events of the next tile on this thread.
    static EVENTS: Cell<Vec<crate::events::Occurred>> = const { Cell::new(Vec::new()) };
}

/// Below this many rows in a stage, waking other threads costs more than
/// it saves; run the tiles on the calling thread.
const SERIAL_ROWS: usize = 4_096;

/// Run every tile; tiles are independent, so any order and any thread
/// gives the same result. On errors, the one of the first tile is returned.
pub(crate) fn run_tiles(shared: &StageShared<'_>, items: &[WorkItem]) -> Result<(), AccessError> {
    let rows: usize = items.iter().map(|item| item.len).sum();
    if rayon::current_num_threads() <= 1 || items.len() <= 1 || rows < SERIAL_ROWS {
        for item in items {
            run_tile(shared, item)?;
        }
        return Ok(());
    }
    let first_error = items
        .par_iter()
        .enumerate()
        .filter_map(|(i, item)| run_tile(shared, item).err().map(|e| (i, e)))
        .min_by_key(|(i, _)| *i);
    match first_error {
        Some((_, err)) => Err(err),
        None => Ok(()),
    }
}

fn run_tile(shared: &StageShared<'_>, item: &WorkItem) -> Result<(), AccessError> {
    let storage = shared.owned.world.storage(item.archetype);
    let storage = storage.expect("planned from this world");
    let system = &shared.systems[item.system];
    let SystemCode::Rows(f) = &system.code else {
        return Ok(());
    };
    for &component in &system.writes {
        let column = storage
            .column(component)
            .map_err(|_| AccessError::UndeclaredWrite {
                system: system.name.clone(),
                component,
            })?;
        let (cur, nxt, rows) =
            column
                .page_ptrs(item.page)
                .ok_or_else(|| AccessError::RowOutOfChunk {
                    system: system.name.clone(),
                    row: item.start,
                    len: 0,
                })?;
        if item.start + item.len > rows {
            return Err(AccessError::RowOutOfChunk {
                system: system.name.clone(),
                row: item.start + item.len,
                len: rows,
            });
        }
        let stride = column.stride();
        // SAFETY: rows `start..start + len` exist in this page (checked);
        // this tile is the only writer of these next-buffer rows in the
        // stage and the current buffer is not written (module docs).
        unsafe {
            ptr::copy_nonoverlapping(
                cur.as_ptr().add(item.start * stride),
                nxt.as_ptr().add(item.start * stride),
                item.len * stride,
            );
        }
    }
    let chunk = Chunk {
        system_index: item.system,
        events: EVENTS.take().into(),
        system,
        info: shared.info,
        storage,
        page: item.page,
        start: item.start,
        len: item.len,
        owned: shared.owned,
        ghosts: shared.ghosts,
        views: shared.views,
        commands: shared.commands,
        taken: Cell::new(0),
    };
    f(&chunk)?;
    let mut events = chunk.events.into_inner();
    if !events.is_empty() {
        shared.events.lock().unwrap().append(&mut events);
    }
    EVENTS.set(events);
    Ok(())
}

/// End of a stage: the written next buffers become current.
pub(crate) fn apply_swaps(world: &mut World, swaps: &mut Vec<(ArchetypeId, ComponentId)>) {
    swaps.sort_unstable();
    swaps.dedup();
    for &(archetype, component) in swaps.iter() {
        if let Some(storage) = world.storage_mut(archetype) {
            if let Ok(column) = storage.column_mut(component) {
                column.swap_buffers();
            }
        }
    }
    swaps.clear();
}
