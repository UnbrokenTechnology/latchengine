//! The last ticks of a simulation, kept so that a late input can be put
//! where it belongs: restore the state its tick started from, then run
//! forward again.

use super::{Key, SimError, Simulation, StateFrame};
use crate::ecs::storage::ComponentColumn;
use crate::ecs::{
    meta_of, raw_codec, ArchetypeId, ArchetypeLayout, Component, LayoutError, SavedLayout,
};
use crate::{Position, Velocity};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::sync::Arc;

/// How many ticks back an input may still arrive: 16 ticks of 16 ms are
/// 256 ms, the lower limit of human reaction time. A longer window shows
/// as rubber banding.
pub const ROLLBACK_TICKS: u64 = 16;

/// The start-of-tick states of the last [`ROLLBACK_TICKS`] ticks of one
/// simulation.
///
/// Call [`record`](Self::record) before every tick. A column that was not
/// written since the previous record is shared with it, not copied; a
/// column that was written is copied into a buffer taken back from the
/// state that just left the window. Border copies are not kept: after
/// [`rewind`](Self::rewind), send them again for that tick.
pub struct History {
    frames: VecDeque<Frame>,
    /// The state of the coming tick, published before that tick began, and
    /// the bytes copied for it. `record` takes over its columns, so a state
    /// that is both published and kept is copied once.
    early: Option<(Arc<Frame>, usize)>,
    spare: Vec<Vec<u8>>,
    share: bool,
    copied: usize,
    shared: usize,
}

pub(super) struct Frame {
    pub(super) tick: u64,
    pub(super) seed: u64,
    /// In ascending archetype id order, empty archetypes left out.
    pub(super) archetypes: Vec<ArchetypeFrame>,
}

pub(super) struct ArchetypeFrame {
    pub(super) id: ArchetypeId,
    pub(super) layout: ArchetypeLayout,
    pub(super) rows: usize,
    /// One per component, in layout order.
    pub(super) columns: Vec<ColumnImage>,
}

pub(super) struct ColumnImage {
    /// The column's current buffer, rows in storage order.
    pub(super) bytes: Arc<Vec<u8>>,
    /// The column's token when `bytes` was read. While the column still
    /// shows this token, its current buffer is still `bytes`.
    revision: Arc<()>,
    /// The layout the bytes were read with, checked before going back
    /// (`None` for a component raw bytes may not carry between programs:
    /// inside one program its bytes are still put back as they were).
    saved: Option<SavedLayout>,
}

impl ArchetypeFrame {
    /// The key of every row, as stored. `None` without a key column.
    pub(super) fn keys(&self) -> Option<&[[u8; 8]]> {
        let components = self.layout.components();
        let index = components.iter().position(|&c| c == Key::id())?;
        Some(self.columns.get(index)?.bytes.as_chunks::<8>().0)
    }

    /// Does every column hold one whole value per row?
    pub(super) fn check(&self) -> Result<(), SimError> {
        let components = self.layout.components();
        let bad = |reason: &str| SimError::BadSnapshot {
            reason: reason.into(),
        };
        if components.len() != self.columns.len() {
            return Err(bad("an archetype needs one column per component"));
        }
        if self.keys().is_none_or(|keys| keys.len() != self.rows) {
            return Err(bad("an archetype needs one key per row"));
        }
        for (&component, image) in components.iter().zip(&self.columns) {
            let stride = meta_of(component)
                .ok_or(LayoutError::UnknownComponent { component })?
                .stride;
            let expected = self.rows.saturating_mul(stride);
            if image.bytes.len() != expected {
                return Err(LayoutError::Truncated {
                    component,
                    rows: self.rows,
                    stride,
                    expected,
                    got: image.bytes.len(),
                }
                .into());
            }
        }
        Ok(())
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            frames: VecDeque::with_capacity(ROLLBACK_TICKS as usize + 1),
            early: None,
            spare: Vec::new(),
            share: true,
            copied: 0,
            shared: 0,
        }
    }

    /// For measuring only: copy every column on every record.
    #[doc(hidden)]
    pub fn copy_everything(mut self) -> Self {
        self.share = false;
        self
    }

    /// The oldest tick [`rewind`](Self::rewind) can go back to.
    pub fn oldest(&self) -> Option<u64> {
        self.frames.front().map(|f| f.tick)
    }

    pub fn newest(&self) -> Option<u64> {
        self.frames.back().map(|f| f.tick)
    }

    pub fn holds(&self, tick: u64) -> bool {
        self.oldest().is_some_and(|oldest| tick >= oldest)
            && self.newest().is_some_and(|newest| tick <= newest)
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn clear(&mut self) {
        self.early = None;
        while let Some(frame) = self.frames.pop_back() {
            self.reclaim(frame);
        }
    }

    /// Bytes the last `record` copied, and bytes it shared with the record
    /// before it.
    pub fn last_record(&self) -> (usize, usize) {
        (self.copied, self.shared)
    }

    /// Bytes of component data held, each shared buffer counted once.
    pub fn byte_len(&self) -> usize {
        let mut seen: Vec<*const Vec<u8>> = Vec::new();
        let mut total = 0;
        for column in self
            .frames
            .iter()
            .flat_map(|f| f.archetypes.iter())
            .flat_map(|a| a.columns.iter())
        {
            let ptr = Arc::as_ptr(&column.bytes);
            if seen.last() != Some(&ptr) && !seen.contains(&ptr) {
                seen.push(ptr);
                total += column.bytes.len();
            }
        }
        total
    }

    /// Keep the state `sim` is in now: the start of its next tick. Call it
    /// after the hand-overs and spawns of this tick boundary and before
    /// `tick`. Recording a tick again replaces it; a tick that does not
    /// follow the newest one held starts a new history.
    pub fn record(&mut self, sim: &Simulation) {
        let tick = sim.tick_number();
        match self.newest() {
            Some(newest) if newest == tick => {}
            Some(newest) if newest + 1 == tick => {}
            Some(_) => self.clear(),
            None => {}
        }
        let previous = match self.frames.back() {
            Some(frame) if frame.tick == tick => self.frames.pop_back(),
            _ => None,
        };
        let early = self.early.take().filter(|(frame, _)| frame.tick == tick);
        let frame = {
            let (early, before) = match &early {
                Some((frame, copied)) => (Some(frame.as_ref()), *copied),
                None => (None, 0),
            };
            let base = previous.as_ref().or(early).or(self.frames.back());
            let (frame, copied, shared) =
                capture(sim, base.filter(|_| self.share), &mut self.spare);
            self.copied = copied + before;
            self.shared = shared;
            frame
        };
        if let Some(previous) = previous {
            self.reclaim(previous);
        }
        self.frames.push_back(frame);
        while self.frames.len() > ROLLBACK_TICKS as usize {
            let old = self.frames.pop_front().expect("length checked");
            self.reclaim(old);
        }
    }

    /// The state `sim` is in now, to hand to a client. The `record` of the
    /// coming tick shares its columns: a state published right after its
    /// tick costs no second copy, only an earlier one.
    pub(crate) fn publish(&mut self, sim: &Simulation) -> StateFrame {
        let base = self.frames.back().filter(|_| self.share);
        let (frame, copied, _) = capture(sim, base, &mut self.spare);
        let frame = Arc::new(frame);
        self.early = Some((frame.clone(), copied));
        StateFrame::new(frame, sim.events().to_vec())
    }

    /// Put `sim` back to the start of `tick` and forget the ticks after it.
    /// Border copies are cleared, as for `Simulation::restore`.
    pub fn rewind(&mut self, sim: &mut Simulation, tick: u64) -> Result<(), SimError> {
        let oldest = self.oldest();
        let Some(index) = self.frames.iter().position(|f| f.tick == tick) else {
            return Err(SimError::TickNotHeld { tick, oldest });
        };
        self.early = None;
        // As for a snapshot, nothing is changed before every column is
        // known to hold whole values of the layout it was kept with.
        for archetype in &self.frames[index].archetypes {
            let components = archetype.layout.components();
            for (&component, image) in components.iter().zip(&archetype.columns) {
                if let Some(saved) = &image.saved {
                    let codec = raw_codec(component)?;
                    codec.check_saved(saved)?;
                    codec.check_column(archetype.rows, &image.bytes)?;
                }
            }
        }
        while self.frames.len() > index + 1 {
            let later = self.frames.pop_back().expect("length checked");
            self.reclaim(later);
        }
        let frame = self.frames.back_mut().expect("the frame found above");
        sim.restore_columns(
            frame.tick,
            frame.seed,
            frame.archetypes.iter().map(|a| {
                let columns = a.columns.iter().map(|c| c.bytes.as_slice()).collect();
                (&a.layout, a.rows, columns)
            }),
        )?;
        // The rebuilt columns hold exactly these bytes: take their tokens,
        // so the next record shares what the re-run does not write.
        // A locked axis may have rewritten two of them: those keep their
        // old token and are copied once more.
        let locked = sim.axis_locked();
        for archetype in &mut frame.archetypes {
            if let Some(storage) = sim.world().storage(archetype.id) {
                for (image, column) in archetype.columns.iter_mut().zip(storage.columns()) {
                    let id = column.plan().component_id;
                    if !(locked && (id == Position::id() || id == Velocity::id())) {
                        image.revision = column.revision().clone();
                    }
                }
            }
        }
        Ok(())
    }

    fn reclaim(&mut self, frame: Frame) {
        for column in frame.archetypes.into_iter().flat_map(|a| a.columns) {
            if let Ok(buffer) = Arc::try_unwrap(column.bytes) {
                if self.spare.len() < 4096 {
                    self.spare.push(buffer);
                }
            }
        }
    }
}

fn capture(
    sim: &Simulation,
    base: Option<&Frame>,
    spare: &mut Vec<Vec<u8>>,
) -> (Frame, usize, usize) {
    let (mut copied, mut shared) = (0, 0);
    let mut archetypes = Vec::new();
    let mut base_archetypes = base.map(|f| f.archetypes.iter().peekable());
    for (id, storage) in sim.world().archetypes() {
        if storage.is_empty() {
            continue;
        }
        // Both lists are in ascending id order.
        let old = base_archetypes.as_mut().and_then(|iter| {
            while iter.next_if(|a| a.id < id).is_some() {}
            iter.next_if(|a| a.id == id)
        });
        let rows = storage.entity_count();
        let old = old.filter(|a| a.rows == rows && a.columns.len() == storage.columns().len());
        let mut columns = Vec::with_capacity(storage.columns().len());
        for (index, column) in storage.columns().iter().enumerate() {
            let len = column.len() * column.stride();
            let kept = old
                .map(|a| &a.columns[index])
                .filter(|image| Arc::ptr_eq(&image.revision, column.revision()));
            if let Some(image) = kept {
                debug_assert!(
                    same_bytes(column, &image.bytes),
                    "column {} changed without a new revision",
                    column.plan().component_id
                );
                shared += len;
                columns.push(ColumnImage {
                    bytes: image.bytes.clone(),
                    revision: image.revision.clone(),
                    saved: image.saved,
                });
                continue;
            }
            let mut bytes = take_buffer(spare, len);
            copy_column(column, &mut bytes, len >= PARALLEL_BYTES);
            copied += len;
            columns.push(ColumnImage {
                bytes: Arc::new(bytes),
                revision: column.revision().clone(),
                saved: raw_codec(column.plan().component_id)
                    .ok()
                    .map(|codec| codec.saved()),
            });
        }
        archetypes.push(ArchetypeFrame {
            id,
            layout: storage.plan().layout.clone(),
            rows,
            columns,
        });
    }
    let frame = Frame {
        tick: sim.tick_number(),
        seed: sim.seed(),
        archetypes,
    };
    (frame, copied, shared)
}

/// A column this large is copied page by page on the worker threads.
const PARALLEL_BYTES: usize = 1 << 20;

/// Fill `bytes` with the rows of `column`.
fn copy_column(column: &ComponentColumn, bytes: &mut [u8], parallel: bool) {
    let stride = column.stride();
    let mut pages = Vec::with_capacity(column.page_count());
    let mut rest = bytes;
    for page in 0..column.page_count() {
        let rows = column.page_range(page);
        let (run, after) = rest.split_at_mut(rows.len() * stride);
        pages.push((rows, run));
        rest = after;
    }
    let copy = |(rows, run): (std::ops::Range<usize>, &mut [u8])| {
        let from = column.slice_read(rows).expect("a page of the column");
        run.copy_from_slice(from);
    };
    if parallel {
        pages.into_par_iter().for_each(copy);
    } else {
        pages.into_iter().for_each(copy);
    }
}

/// A buffer of `len` bytes to overwrite: a used one of the nearest size
/// when there is one (its old bytes stay, so nothing is cleared twice).
fn take_buffer(spare: &mut Vec<Vec<u8>>, len: usize) -> Vec<u8> {
    let best = spare
        .iter()
        .enumerate()
        .filter(|(_, b)| b.capacity() >= len)
        .min_by_key(|(_, b)| b.capacity())
        .map(|(i, _)| i);
    let mut buffer = match best {
        Some(i) => spare.swap_remove(i),
        None => Vec::with_capacity(len),
    };
    buffer.resize(len, 0);
    buffer
}

fn same_bytes(column: &ComponentColumn, image: &[u8]) -> bool {
    let mut at = 0;
    for page in 0..column.page_count() {
        let Ok(run) = column.slice_read(column.page_range(page)) else {
            return false;
        };
        if image.get(at..at + run.len()) != Some(run) {
            return false;
        }
        at += run.len();
    }
    at == image.len()
}
