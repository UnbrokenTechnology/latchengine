//! The last ticks of a simulation, kept so that a late input can be put
//! where it belongs: restore the state its tick started from, then run
//! forward again.

use super::{Key, SimError, Simulation, StateFrame};
use crate::ecs::storage::{ArchetypePlan, ComponentColumn, Revision};
use crate::ecs::{
    raw_codec, with_meta, ArchetypeId, ArchetypeLayout, Component, LayoutError, SavedLayout,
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
/// state that just left the window, so once the window is full a record
/// asks for no memory. Border copies are not kept: after
/// [`rewind`](Self::rewind), send them again for that tick.
pub struct History {
    frames: VecDeque<Frame>,
    /// The state of the coming tick, published before that tick began, and
    /// the bytes copied for it. `record` takes over its columns, so a state
    /// that is both published and kept is copied once.
    early: Option<(Arc<Frame>, usize)>,
    /// States handed out by `publish`, held here too so that their memory
    /// comes back once nobody else holds them.
    published: Vec<Arc<Frame>>,
    spare: Spare,
    share: bool,
    copied: usize,
    shared: usize,
}

/// Memory of states that are gone, for the next ones.
#[derive(Default)]
struct Spare {
    /// Each held by nobody else.
    buffers: Kept<Arc<Vec<u8>>>,
    /// Empty lists.
    columns: Kept<Vec<ColumnImage>>,
    /// The most columns of an archetype so far.
    widest: usize,
    archetypes: Kept<Vec<ArchetypeFrame>>,
    /// Without archetypes, each held by nobody else.
    frames: Kept<Arc<Frame>>,
}

/// Things to use again. There is room for all that were made, so that the
/// day they all come back asks for no memory.
struct Kept<T> {
    list: Vec<T>,
    made: usize,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        let (list, made) = (Vec::new(), 0);
        Self { list, made }
    }
}

impl<T> Kept<T> {
    /// Say that one more is made.
    fn count(&mut self) {
        // Who holds on to states takes some away for good.
        self.made = (self.made + 1).min(MOST_SPARE);
        let more = self.made.saturating_sub(self.list.len());
        self.list.reserve(more);
    }

    fn take(&mut self) -> T
    where
        T: Default,
    {
        self.list.pop().unwrap_or_else(|| {
            self.count();
            T::default()
        })
    }

    fn give_back(&mut self, one: T) {
        if self.list.len() < MOST_SPARE {
            self.list.push(one);
        }
    }
}

/// Most buffers kept for later, and most published states waited for.
const MOST_SPARE: usize = 4_096;
const MOST_PUBLISHED: usize = 64;

#[derive(Default)]
pub(super) struct Frame {
    pub(super) tick: u64,
    pub(super) seed: u64,
    /// In ascending archetype id order, empty archetypes left out.
    pub(super) archetypes: Vec<ArchetypeFrame>,
    /// Of the tick before, in a published state only.
    pub(super) events: Vec<crate::events::Occurred>,
}

pub(super) struct ArchetypeFrame {
    pub(super) id: ArchetypeId,
    plan: Arc<ArchetypePlan>,
    pub(super) rows: usize,
    /// One per component, in layout order.
    pub(super) columns: Vec<ColumnImage>,
}

pub(super) struct ColumnImage {
    /// The column's current buffer, rows in storage order.
    pub(super) bytes: Arc<Vec<u8>>,
    /// The column's token when `bytes` was read. While the column still
    /// shows this token, its current buffer is still `bytes`.
    revision: Revision,
    /// The layout the bytes were read with, checked before going back
    /// (`None` for a component raw bytes may not carry between programs:
    /// inside one program its bytes are still put back as they were).
    saved: Option<SavedLayout>,
}

impl ArchetypeFrame {
    pub(super) fn layout(&self) -> &ArchetypeLayout {
        &self.plan.layout
    }

    /// The key of every row, as stored. `None` without a key column.
    pub(super) fn keys(&self) -> Option<&[[u8; 8]]> {
        let components = self.layout().components();
        let index = components.iter().position(|&c| c == Key::id())?;
        Some(self.columns.get(index)?.bytes.as_chunks::<8>().0)
    }

    /// Does every column hold one whole value per row?
    pub(super) fn check(&self) -> Result<(), SimError> {
        let components = self.layout().components();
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
            let stride = with_meta(component, |meta| meta.stride)
                .ok_or(LayoutError::UnknownComponent { component })?;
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
            published: Vec::new(),
            spare: Spare::default(),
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
            self.spare.take_back(frame);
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
            self.spare.take_back(previous);
        }
        self.frames.push_back(frame);
        while self.frames.len() > ROLLBACK_TICKS as usize {
            let old = self.frames.pop_front().expect("length checked");
            self.spare.take_back(old);
        }
    }

    /// The state `sim` is in now, to hand to a client. The `record` of the
    /// coming tick shares its columns: a state published right after its
    /// tick costs no second copy, only an earlier one.
    pub(crate) fn publish(&mut self, sim: &Simulation) -> StateFrame {
        self.early = None;
        let mut at = 0;
        while at < self.published.len() {
            if let Some(frame) = Arc::get_mut(&mut self.published[at]) {
                let mut events = std::mem::take(&mut frame.events);
                events.clear();
                self.spare.take_back(std::mem::take(frame));
                frame.events = events;
                self.spare.frames.give_back(self.published.swap_remove(at));
            } else {
                at += 1;
            }
        }
        let base = self.frames.back().filter(|_| self.share);
        let (mut state, copied, _) = capture(sim, base, &mut self.spare);
        let mut frame = self.spare.frames.take();
        let empty = Arc::get_mut(&mut frame).expect("held by nobody else");
        state.events = std::mem::take(&mut empty.events);
        state.events.reserve(sim.events_room());
        state.events.extend_from_slice(sim.events());
        *empty = state;
        // Someone who keeps very many of them keeps their memory too.
        if self.published.len() < MOST_PUBLISHED {
            self.published.push(frame.clone());
        }
        self.early = Some((frame.clone(), copied));
        StateFrame::new(frame)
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
            let components = archetype.layout().components();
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
            self.spare.take_back(later);
        }
        let frame = self.frames.back_mut().expect("the frame found above");
        sim.restore_columns(
            frame.tick,
            frame.seed,
            frame.archetypes.iter().map(|a| {
                let columns = a.columns.iter().map(|c| c.bytes.as_slice());
                (a.layout(), a.rows, columns)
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
                        image.revision = column.revision();
                    }
                }
            }
        }
        Ok(())
    }
}

impl Spare {
    fn take_back(&mut self, mut frame: Frame) {
        for mut archetype in frame.archetypes.drain(..) {
            for mut column in archetype.columns.drain(..) {
                if Arc::get_mut(&mut column.bytes).is_some() {
                    self.buffers.give_back(column.bytes);
                }
            }
            self.columns.give_back(archetype.columns);
        }
        if frame.archetypes.capacity() > 0 {
            self.archetypes.give_back(frame.archetypes);
        }
    }

    /// A buffer of `len` bytes to overwrite, with room for `most`: a used
    /// one of the nearest size when there is one (its old bytes stay, so
    /// nothing is cleared twice). When all are too small the largest makes
    /// way for a bigger one, so a growing world does not leave a trail of
    /// buffers nobody can use. `most` is what the column ever held: with
    /// entities that come and go, any buffer does for any tick.
    fn buffer(&mut self, len: usize, most: usize) -> Arc<Vec<u8>> {
        let sizes = self.buffers.list.iter().map(|b| b.capacity()).enumerate();
        let fits = sizes.clone().filter(|&(_, size)| size >= most);
        let mut buffer = if let Some((i, _)) = fits.min_by_key(|&(_, size)| size) {
            self.buffers.list.swap_remove(i)
        } else {
            if let Some((i, _)) = sizes.max_by_key(|&(_, size)| size) {
                self.buffers.list.swap_remove(i);
            } else {
                self.buffers.count();
            }
            // Some room, so that a slowly growing world does not come here
            // every tick.
            Arc::new(Vec::with_capacity(most + most / 8))
        };
        Arc::get_mut(&mut buffer)
            .expect("held by nobody else")
            .resize(len, 0);
        buffer
    }
}

fn capture(sim: &Simulation, base: Option<&Frame>, spare: &mut Spare) -> (Frame, usize, usize) {
    let (mut copied, mut shared) = (0, 0);
    let mut archetypes = spare.archetypes.take();
    // Any list does for any use, so each has room for the longest.
    archetypes.reserve(sim.world().archetypes().count());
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
        let mut columns = spare.columns.take();
        spare.widest = spare.widest.max(storage.columns().len());
        columns.reserve(spare.widest);
        for (index, column) in storage.columns().iter().enumerate() {
            let len = column.len() * column.stride();
            let kept = old
                .map(|a| &a.columns[index])
                .filter(|image| image.revision == column.revision());
            if let Some(image) = kept {
                debug_assert!(
                    same_bytes(column, &image.bytes),
                    "column {} changed without a new revision",
                    column.plan().component_id
                );
                shared += len;
                columns.push(ColumnImage {
                    bytes: image.bytes.clone(),
                    revision: image.revision,
                    saved: image.saved,
                });
                continue;
            }
            let mut bytes = spare.buffer(len, storage.most_entities() * column.stride());
            let to = Arc::get_mut(&mut bytes).expect("held by nobody else");
            copy_column(column, to, len >= PARALLEL_BYTES);
            copied += len;
            columns.push(ColumnImage {
                bytes,
                revision: column.revision(),
                saved: raw_codec(column.plan().component_id)
                    .ok()
                    .map(|codec| codec.saved()),
            });
        }
        archetypes.push(ArchetypeFrame {
            id,
            plan: storage.shared_plan().clone(),
            rows,
            columns,
        });
    }
    let frame = Frame {
        tick: sim.tick_number(),
        seed: sim.seed(),
        archetypes,
        events: Vec::new(),
    };
    (frame, copied, shared)
}

/// A column this large is copied page by page on the worker threads.
const PARALLEL_BYTES: usize = 1 << 20;

/// Fill `bytes` with the rows of `column`.
fn copy_column(column: &ComponentColumn, bytes: &mut [u8], parallel: bool) {
    // Every page but the last is full.
    let page_bytes = (column.rows_per_page() * column.stride()).max(1);
    let copy = |(page, run): (usize, &mut [u8])| {
        let from = column.slice_read(column.page_range(page));
        run.copy_from_slice(from.expect("a page of the column"));
    };
    if parallel {
        bytes.par_chunks_mut(page_bytes).enumerate().for_each(copy);
    } else {
        bytes.chunks_mut(page_bytes).enumerate().for_each(copy);
    }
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

#[cfg(test)]
mod tests {
    use super::Spare;

    #[test]
    fn a_growing_world_leaves_no_trail_of_small_buffers() {
        let mut spare = Spare::default();
        for len in (100..10_000).step_by(50) {
            let two = [spare.buffer(len, len), spare.buffer(len / 2, len / 2)];
            assert_eq!((two[0].len(), two[1].len()), (len, len / 2));
            two.into_iter().for_each(|b| spare.buffers.give_back(b));
            assert!(
                spare.buffers.list.len() <= 3,
                "{} buffers",
                spare.buffers.list.len()
            );
        }
    }
}
