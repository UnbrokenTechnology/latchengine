use crate::{
    ecs::{meta_of, ArchetypeLayout, Component, ComponentId, ComponentMeta, EntityId},
    pool::{PagedPool, PoolError},
};
use latch_env::memory::Memory;
use std::{
    alloc::{alloc, dealloc, handle_alloc_error, Layout},
    collections::HashMap,
    mem,
    num::NonZeroUsize,
    ops::Range,
    ptr::{self, NonNull},
    slice,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock,
    },
};
use thiserror::Error;

use super::{PagedSlices, PagedSlicesMut};

#[derive(Debug, Clone)]
pub struct ColumnPlan {
    pub component_id: ComponentId,
    pub meta: ComponentMeta,
}

#[derive(Debug, Clone)]
pub struct ArchetypePlan {
    pub layout: ArchetypeLayout,
    pub bytes_per_row: NonZeroUsize,
    pub rows_per_page: NonZeroUsize,
    pub page_bytes: NonZeroUsize,
    pub columns: Vec<ColumnPlan>,
}

#[derive(Debug, Clone, Copy)]
pub struct PageBudget {
    pub l2_bytes: NonZeroUsize,
}

impl PageBudget {
    #[inline]
    pub fn detect() -> Self {
        let l2 = Memory::detect().l2;
        let l2_bytes = NonZeroUsize::new(l2).expect("L2 cache size must be non-zero");
        Self { l2_bytes }
    }

    #[inline]
    pub fn with_l2_bytes(bytes: NonZeroUsize) -> Self {
        Self { l2_bytes: bytes }
    }
}

impl Default for PageBudget {
    fn default() -> Self {
        Self::detect()
    }
}

pub fn plan_archetype(
    layout: ArchetypeLayout,
    budget: PageBudget,
) -> Result<ArchetypePlan, PlanError> {
    let mut columns = Vec::with_capacity(layout.components().len());
    let mut bytes_per_row = std::mem::size_of::<EntityId>();

    for &component_id in layout.components() {
        let meta =
            meta_of(component_id).ok_or(PlanError::ComponentNotRegistered { component_id })?;
        bytes_per_row = bytes_per_row
            .checked_add(meta.stride)
            .ok_or(PlanError::BytesPerRowOverflow)?;
        columns.push(ColumnPlan { component_id, meta });
    }

    let bytes_per_row = NonZeroUsize::new(bytes_per_row).ok_or(PlanError::BytesPerRowZero)?;
    let rows_per_page = compute_rows_per_page(bytes_per_row, budget.l2_bytes);
    let rows_per_page =
        NonZeroUsize::new(rows_per_page).ok_or(PlanError::RowsPerPageZero { bytes_per_row })?;
    let page_bytes = rows_per_page
        .get()
        .checked_mul(bytes_per_row.get())
        .and_then(NonZeroUsize::new)
        .ok_or(PlanError::PageBytesOverflow {
            rows_per_page,
            bytes_per_row,
        })?;

    Ok(ArchetypePlan {
        layout,
        bytes_per_row,
        rows_per_page,
        page_bytes,
        columns,
    })
}

struct BytePage {
    ptr: NonNull<u8>,
    len: usize,
    capacity_rows: usize,
    stride: usize,
    align: usize,
    alloc_size: usize,
}

impl BytePage {
    fn with_capacity(rows: usize, stride: usize, align: usize) -> Self {
        debug_assert!(
            align.is_power_of_two(),
            "page alignment must be power-of-two"
        );
        let total = rows
            .checked_mul(stride)
            .expect("byte page allocation overflow");
        let alloc_size = total.max(align);
        let layout = Layout::from_size_align(alloc_size, align).expect("invalid layout");
        let ptr = unsafe { alloc(layout) };
        let ptr = NonNull::new(ptr).unwrap_or_else(|| handle_alloc_error(layout));
        Self {
            ptr,
            len: 0,
            capacity_rows: rows,
            stride,
            align,
            alloc_size,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.len
    }

    #[inline]
    fn is_full(&self) -> bool {
        self.len == self.capacity_rows
    }

    fn alloc_one(&mut self) -> usize {
        assert!(self.len < self.capacity_rows);
        let idx = self.len;
        self.len += 1;
        idx
    }

    fn extend(&mut self, count: usize) {
        assert!(self.len + count <= self.capacity_rows);
        self.len += count;
    }

    fn slice_bytes(&self, row_start: usize, rows: usize) -> &[u8] {
        let offset = row_start * self.stride;
        let len_bytes = rows * self.stride;
        unsafe {
            // SAFETY: callers validate range, so the slice stays within the allocated buffer.
            slice::from_raw_parts(self.ptr.as_ptr().add(offset), len_bytes)
        }
    }

    fn slice_bytes_mut(&mut self, row_start: usize, rows: usize) -> &mut [u8] {
        let offset = row_start * self.stride;
        let len_bytes = rows * self.stride;
        unsafe {
            // SAFETY: callers validate range, giving exclusive access within the buffer.
            slice::from_raw_parts_mut(self.ptr.as_ptr().add(offset), len_bytes)
        }
    }

    fn row_bytes(&self, row: usize) -> &[u8] {
        self.slice_bytes(row, 1)
    }

    fn write_row(&mut self, row: usize, bytes: &[u8]) {
        debug_assert_eq!(bytes.len(), self.stride);
        let dst = self.slice_bytes_mut(row, 1);
        unsafe {
            // SAFETY: `dst` has length `stride`, matching the source buffer.
            ptr::copy_nonoverlapping(bytes.as_ptr(), dst.as_mut_ptr(), self.stride);
        }
    }

    fn pop_one(&mut self) {
        if self.len > 0 {
            self.len -= 1;
        }
    }
}

// SAFETY: a `BytePage` owns its allocation alone, like a `Box<[u8]>`; it
// has no shared state and no interior mutability through `&self`. The
// scheduler writes through `ComponentColumn::page_ptrs` only to rows no
// other thread touches (see `scheduler::stage_runner`).
unsafe impl Send for BytePage {}
unsafe impl Sync for BytePage {}

impl Drop for BytePage {
    fn drop(&mut self) {
        let layout = Layout::from_size_align(self.alloc_size, self.align).expect("invalid layout");
        unsafe {
            dealloc(self.ptr.as_ptr(), layout);
        }
    }
}

fn compute_rows_per_page(bytes_per_row: NonZeroUsize, budget_bytes: NonZeroUsize) -> usize {
    let max_rows = budget_bytes.get() / bytes_per_row.get();
    let max_rows = max_rows.max(1);
    floor_power_of_two(max_rows)
}

fn floor_power_of_two(value: usize) -> usize {
    debug_assert!(value > 0);
    if value == 0 {
        return 0;
    }
    let highest_bit = usize::BITS - value.leading_zeros() - 1;
    1usize << highest_bit
}

#[derive(Debug, Error)]
pub enum PlanError {
    #[error("component id {component_id} not registered")]
    ComponentNotRegistered { component_id: ComponentId },
    #[error("bytes per row evaluated to zero")]
    BytesPerRowZero,
    #[error("bytes per row overflowed usize::MAX")]
    BytesPerRowOverflow,
    #[error("rows per page computed as zero (bytes_per_row={bytes_per_row})")]
    RowsPerPageZero { bytes_per_row: NonZeroUsize },
    #[error(
        "page byte budget overflow (rows_per_page={rows_per_page}, bytes_per_row={bytes_per_row})"
    )]
    PageBytesOverflow {
        rows_per_page: NonZeroUsize,
        bytes_per_row: NonZeroUsize,
    },
}

#[derive(Debug, Error)]
pub enum ColumnError {
    #[error("range [{start}, {end}) is out of bounds for len {len}")]
    RangeOutOfBounds {
        start: usize,
        end: usize,
        len: usize,
    },
    #[error("range [{start}, {end}) crosses page boundary (rows_per_page={rows_per_page})")]
    RangeCrossesPage {
        start: usize,
        end: usize,
        rows_per_page: usize,
    },
    #[error("index {index} out of bounds for len {len}")]
    IndexOutOfBounds { index: usize, len: usize },
    #[error("stride mismatch: expected {expected} bytes, got {got} bytes")]
    StrideMismatch { expected: usize, got: usize },
    #[error("type mismatch for component: expected stride {expected_stride} bytes (align {expected_align}), but got stride {actual_stride} (align {actual_align})")]
    TypeMismatch {
        expected_stride: usize,
        expected_align: usize,
        actual_stride: usize,
        actual_align: usize,
    },
}

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("component id {component_id} not present in archetype")]
    ColumnMissing { component_id: ComponentId },
    #[error("duplicate column request for component id {component_id}")]
    DuplicateColumnRequest { component_id: ComponentId },
    #[error(transparent)]
    Column(#[from] ColumnError),
    #[error("entity pool error: {0:?}")]
    EntityPool(PoolError),
    #[error("index {index} out of bounds for len {len}")]
    IndexOutOfBounds { index: usize, len: usize },
}

/// Names the contents a column had at some time. No other contents of any
/// column in this process ever get the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision(u64);

impl Revision {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

pub struct ComponentColumn {
    // A cache can hold this token while the current buffer is unchanged.
    // Only watched columns take one. A restored column gets a new token.
    revision: OnceLock<Revision>,
    plan: ColumnPlan,
    rows_per_page: usize,
    stride: usize,
    align: usize,
    shift: u32,
    mask: usize,
    cur_pages: Vec<BytePage>,
    nxt_pages: Vec<BytePage>,
    /// Emptied pages (one per buffer), for the next rows: a page is asked
    /// for once.
    spare: Vec<[BytePage; 2]>,
    len: usize,
}

impl ComponentColumn {
    /// Identity of the current contents, for read-only caches.
    pub fn revision(&self) -> Revision {
        *self.revision.get_or_init(Revision::next)
    }

    pub fn new(plan: ColumnPlan, rows_per_page: usize) -> Self {
        debug_assert!(rows_per_page.is_power_of_two());
        let stride = plan.meta.stride;
        let align = plan.meta.align;
        let shift = rows_per_page.trailing_zeros();
        let mask = rows_per_page - 1;
        Self {
            plan,
            rows_per_page,
            stride,
            align,
            shift,
            mask,
            cur_pages: Vec::new(),
            nxt_pages: Vec::new(),
            spare: Vec::new(),
            revision: OnceLock::new(),
            len: 0,
        }
    }

    #[inline]
    pub fn plan(&self) -> &ColumnPlan {
        &self.plan
    }

    #[inline]
    pub fn rows_per_page(&self) -> usize {
        self.rows_per_page
    }

    #[inline]
    pub fn stride(&self) -> usize {
        self.stride
    }

    #[inline]
    pub fn align(&self) -> usize {
        self.align
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn page_count(&self) -> usize {
        self.cur_pages.len()
    }

    pub fn page_range(&self, page_idx: usize) -> Range<usize> {
        let page = self
            .cur_pages
            .get(page_idx)
            .expect("page index out of bounds");
        let start = page_idx << self.shift;
        let end = start + page.len();
        debug_assert!(end <= self.len, "page range exceeds column length");
        start..end
    }

    /// Raw start of page `page_idx` in the current and the next buffer,
    /// with its row count. For the scheduler, which hands out disjoint
    /// tiles of one page to several threads; see `scheduler::stage_runner`.
    pub(crate) fn page_ptrs(&self, page_idx: usize) -> Option<(NonNull<u8>, NonNull<u8>, usize)> {
        let cur = self.cur_pages.get(page_idx)?;
        let nxt = self.nxt_pages.get(page_idx)?;
        debug_assert_eq!(cur.len(), nxt.len());
        Some((cur.ptr, nxt.ptr, cur.len()))
    }

    pub fn alloc_one(&mut self) -> usize {
        self.revision.take();
        let page_idx = self.ensure_page_with_space();
        let local = self.cur_pages[page_idx].alloc_one();
        self.nxt_pages[page_idx].alloc_one();
        let gidx = (page_idx << self.shift) | local;
        self.len += 1;
        gidx
    }

    /// Append `count` rows. They hold no values yet.
    pub fn alloc_bulk(&mut self, mut count: usize) {
        self.revision.take();
        while count > 0 {
            let page_idx = self.ensure_page_with_space();
            let available = self.rows_per_page - self.cur_pages[page_idx].len();
            let take = available.min(count);
            self.cur_pages[page_idx].extend(take);
            self.nxt_pages[page_idx].extend(take);
            self.len += take;
            count -= take;
        }
    }

    /// Drop every row and keep the memory.
    pub fn clear(&mut self) {
        self.revision.take();
        self.len = 0;
        while !self.cur_pages.is_empty() {
            self.retire_last_page();
        }
    }

    fn retire_last_page(&mut self) {
        if let (Some(mut cur), Some(mut nxt)) = (self.cur_pages.pop(), self.nxt_pages.pop()) {
            (cur.len, nxt.len) = (0, 0);
            self.spare.push([cur, nxt]);
        }
    }

    pub fn write_cur_at(&mut self, gidx: usize, bytes: &[u8]) -> Result<(), ColumnError> {
        self.revision.take();
        self.validate_stride(bytes.len())?;
        let (page_idx, local_idx) = self.global_to_local(gidx)?;
        self.cur_pages[page_idx].write_row(local_idx, bytes);
        Ok(())
    }

    pub fn write_next_at(&mut self, gidx: usize, bytes: &[u8]) -> Result<(), ColumnError> {
        self.validate_stride(bytes.len())?;
        let (page_idx, local_idx) = self.global_to_local(gidx)?;
        self.nxt_pages[page_idx].write_row(local_idx, bytes);
        Ok(())
    }

    pub fn write_both_at(&mut self, gidx: usize, bytes: &[u8]) -> Result<(), ColumnError> {
        self.write_cur_at(gidx, bytes)?;
        self.write_next_at(gidx, bytes)?;
        Ok(())
    }

    /// Write whole rows from `start` on into both buffers (rows must
    /// exist). For bulk restores: one copy per page, not per row.
    pub fn write_rows_both(&mut self, start: usize, bytes: &[u8]) -> Result<(), ColumnError> {
        self.revision.take();
        if !bytes.len().is_multiple_of(self.stride) {
            return Err(ColumnError::StrideMismatch {
                expected: self.stride,
                got: bytes.len() % self.stride,
            });
        }
        let rows = bytes.len() / self.stride;
        if start + rows > self.len {
            return Err(ColumnError::RangeOutOfBounds {
                start,
                end: start + rows,
                len: self.len,
            });
        }
        let mut row = start;
        let mut rest = bytes;
        while !rest.is_empty() {
            let (page_idx, local) = self.global_to_local(row)?;
            let n = (self.rows_per_page - local).min(rest.len() / self.stride);
            let (head, tail) = rest.split_at(n * self.stride);
            self.cur_pages[page_idx]
                .slice_bytes_mut(local, n)
                .copy_from_slice(head);
            self.nxt_pages[page_idx]
                .slice_bytes_mut(local, n)
                .copy_from_slice(head);
            row += n;
            rest = tail;
        }
        Ok(())
    }

    /// Overwrite the whole current buffer and leave the next one alone: for
    /// a copy that is shown and never ticked.
    pub(crate) fn overwrite_cur(&mut self, bytes: &[u8]) -> Result<(), ColumnError> {
        let expected = self.len * self.stride;
        if bytes.len() != expected {
            return Err(ColumnError::StrideMismatch {
                expected,
                got: bytes.len(),
            });
        }
        self.revision.take();
        let mut rest = bytes;
        for page in &mut self.cur_pages {
            let rows = page.len();
            let (run, after) = rest.split_at(rows * self.stride);
            page.slice_bytes_mut(0, rows).copy_from_slice(run);
            rest = after;
        }
        Ok(())
    }

    pub fn copy_cur_to_next(&mut self, gidx: usize) -> Result<(), ColumnError> {
        let (page_idx, local_idx) = self.global_to_local(gidx)?;
        let cur = self.cur_pages[page_idx].row_bytes(local_idx);
        self.nxt_pages[page_idx].write_row(local_idx, cur);
        Ok(())
    }

    pub fn slice_read(&self, range: Range<usize>) -> Result<&[u8], ColumnError> {
        let (page_idx, local) = self.localize_range(range)?;
        Ok(self.cur_pages[page_idx].slice_bytes(local.start, local.len()))
    }

    pub fn slice_write(&mut self, range: Range<usize>) -> Result<&mut [u8], ColumnError> {
        let (page_idx, local) = self.localize_range(range)?;
        Ok(self.nxt_pages[page_idx].slice_bytes_mut(local.start, local.len()))
    }

    pub fn slice_rw(&mut self, range: Range<usize>) -> Result<(&[u8], &mut [u8]), ColumnError> {
        let (page_idx, local) = self.localize_range(range)?;
        let read = self.cur_pages[page_idx].slice_bytes(local.start, local.len());
        let write = self.nxt_pages[page_idx].slice_bytes_mut(local.start, local.len());
        Ok((read, write))
    }

    pub fn slice_read_typed<T>(&self, range: Range<usize>) -> Result<&[T], ColumnError> {
        self.validate_typed::<T>()?;
        let (page_idx, local) = self.localize_range(range)?;
        let bytes = self.cur_pages[page_idx].slice_bytes(local.start, local.len());
        Ok(Self::cast_bytes::<T>(bytes, local.len()))
    }

    /// In-place constraint at a stage boundary, while no systems are running.
    pub(crate) fn current_mut<T: crate::ecs::Component>(
        &mut self,
        range: Range<usize>,
    ) -> Result<&mut [T], ColumnError> {
        assert_eq!(self.plan.component_id, T::id());
        self.revision.take();
        self.validate_typed::<T>()?;
        let (page, local) = self.localize_range(range)?;
        let bytes = self.cur_pages[page].slice_bytes_mut(local.start, local.len());
        Ok(Self::cast_bytes_mut::<T>(bytes, local.len()))
    }

    pub fn slice_write_typed<T>(&mut self, range: Range<usize>) -> Result<&mut [T], ColumnError> {
        self.validate_typed::<T>()?;
        let (page_idx, local) = self.localize_range(range)?;
        let bytes = self.nxt_pages[page_idx].slice_bytes_mut(local.start, local.len());
        Ok(Self::cast_bytes_mut::<T>(bytes, local.len()))
    }

    pub fn slice_rw_typed<T>(
        &mut self,
        range: Range<usize>,
    ) -> Result<(&[T], &mut [T]), ColumnError> {
        self.validate_typed::<T>()?;
        let (page_idx, local) = self.localize_range(range)?;
        let read = self.cur_pages[page_idx].slice_bytes(local.start, local.len());
        let write = self.nxt_pages[page_idx].slice_bytes_mut(local.start, local.len());
        Ok((
            Self::cast_bytes::<T>(read, local.len()),
            Self::cast_bytes_mut::<T>(write, local.len()),
        ))
    }

    /// Every page of the current (read) buffer as its own typed slice.
    pub fn pages_read_typed<T>(&self) -> Result<PagedSlices<'_, T>, ColumnError> {
        self.validate_typed::<T>()?;
        let pages = self
            .cur_pages
            .iter()
            .map(|page| Self::cast_bytes::<T>(page.slice_bytes(0, page.len()), page.len()))
            .collect();
        Ok(PagedSlices::new(pages, self.rows_per_page))
    }

    /// Every page of the next (write) buffer as its own typed mutable slice.
    pub fn pages_write_typed<T>(&mut self) -> Result<PagedSlicesMut<'_, T>, ColumnError> {
        self.validate_typed::<T>()?;
        let pages = self
            .nxt_pages
            .iter_mut()
            .map(|page| {
                let rows = page.len();
                Self::cast_bytes_mut::<T>(page.slice_bytes_mut(0, rows), rows)
            })
            .collect();
        Ok(PagedSlicesMut::new(pages, self.rows_per_page))
    }

    pub fn swap_buffers(&mut self) {
        self.revision.take();
        std::mem::swap(&mut self.cur_pages, &mut self.nxt_pages);
    }

    pub fn free_one_swap_remove(
        &mut self,
        gidx: usize,
    ) -> Result<Option<(usize, usize)>, ColumnError> {
        if gidx >= self.len {
            return Err(ColumnError::IndexOutOfBounds {
                index: gidx,
                len: self.len,
            });
        }
        let last_idx = self.len - 1;
        let moved = if gidx != last_idx {
            self.move_row(last_idx, gidx)?;
            Some((last_idx, gidx))
        } else {
            None
        };
        self.pop_last();
        self.len -= 1;
        self.trim_trailing_pages();
        Ok(moved)
    }

    /// Remove rows highest first, each by moving the global last row into it.
    /// `gidxs` are ascending, each once.
    pub fn free_bulk_swap_remove(&mut self, gidxs: &[usize]) -> Result<(), ColumnError> {
        debug_assert!(gidxs.is_sorted_by(|a, b| a < b), "ascending, each once");
        if gidxs.is_empty() {
            return Ok(());
        }
        for &gidx in gidxs.iter().rev() {
            if gidx >= self.len {
                return Err(ColumnError::IndexOutOfBounds {
                    index: gidx,
                    len: self.len,
                });
            }
            let last_idx = self.len - 1;
            if gidx != last_idx {
                self.move_row(last_idx, gidx)?;
            }
            self.pop_last();
            self.len -= 1;
        }
        self.trim_trailing_pages();
        Ok(())
    }

    #[inline]
    pub fn clamp_to_page(&self, start: usize, nominal_len: usize) -> Range<usize> {
        let page_end = self.end_of_page(start).min(self.len);
        let end = (start + nominal_len).min(page_end);
        start..end
    }

    fn ensure_page_with_space(&mut self) -> usize {
        if self
            .cur_pages
            .last()
            .map(|page| page.is_full())
            .unwrap_or(true)
        {
            let new = || BytePage::with_capacity(self.rows_per_page, self.stride, self.align);
            let [cur, nxt] = self.spare.pop().unwrap_or_else(|| [new(), new()]);
            self.cur_pages.push(cur);
            self.nxt_pages.push(nxt);
        }
        self.cur_pages.len() - 1
    }

    fn validate_typed<T>(&self) -> Result<(), ColumnError> {
        let expected_stride = self.stride;
        let expected_align = self.align;
        let actual_stride = mem::size_of::<T>();
        let actual_align = mem::align_of::<T>();
        if actual_stride != expected_stride || actual_align != expected_align {
            return Err(ColumnError::TypeMismatch {
                expected_stride,
                expected_align,
                actual_stride,
                actual_align,
            });
        }
        Ok(())
    }

    fn cast_bytes<T>(bytes: &[u8], rows: usize) -> &[T] {
        debug_assert_eq!(bytes.len(), rows * mem::size_of::<T>());
        unsafe {
            // SAFETY: caller validated the stride and alignment match `T` and there are `rows`
            // consecutive elements in the byte slice.
            slice::from_raw_parts(bytes.as_ptr() as *const T, rows)
        }
    }

    fn cast_bytes_mut<T>(bytes: &mut [u8], rows: usize) -> &mut [T] {
        debug_assert_eq!(bytes.len(), rows * mem::size_of::<T>());
        unsafe {
            // SAFETY: caller validated the stride and alignment match `T` and there are `rows`
            // consecutive elements in the byte slice, giving exclusive access through `bytes`.
            slice::from_raw_parts_mut(bytes.as_mut_ptr() as *mut T, rows)
        }
    }

    fn move_row(&mut self, from: usize, to: usize) -> Result<(), ColumnError> {
        let (from_page, from_local) = self.global_to_local(from)?;
        let (to_page, to_local) = self.global_to_local(to)?;
        if from_page == to_page && from_local == to_local {
            return Ok(());
        }

        let stride = self.stride;
        for pages in [&mut self.cur_pages, &mut self.nxt_pages] {
            if from_page == to_page {
                let page = &mut pages[to_page];
                let bytes = page.slice_bytes_mut(0, page.len);
                let from = from_local * stride;
                bytes.copy_within(from..from + stride, to_local * stride);
            } else {
                let [from, to] = pages
                    .get_disjoint_mut([from_page, to_page])
                    .expect("two pages of the column");
                to.write_row(to_local, from.row_bytes(from_local));
            }
        }
        Ok(())
    }

    fn pop_last(&mut self) {
        self.revision.take();
        if self.len == 0 {
            return;
        }
        let last_idx = self.len - 1;
        let (page_idx, _) = self.global_to_local(last_idx).expect("len guards index");
        self.cur_pages[page_idx].pop_one();
        self.nxt_pages[page_idx].pop_one();
    }

    fn trim_trailing_pages(&mut self) {
        while self
            .cur_pages
            .last()
            .map(|page| page.len() == 0)
            .unwrap_or(false)
        {
            self.retire_last_page();
        }
    }

    fn global_to_local(&self, gidx: usize) -> Result<(usize, usize), ColumnError> {
        if gidx >= self.len {
            return Err(ColumnError::IndexOutOfBounds {
                index: gidx,
                len: self.len,
            });
        }
        let page = gidx >> self.shift;
        let local = gidx & self.mask;
        Ok((page, local))
    }

    fn localize_range(&self, range: Range<usize>) -> Result<(usize, Range<usize>), ColumnError> {
        if range.start > range.end || range.end > self.len {
            return Err(ColumnError::RangeOutOfBounds {
                start: range.start,
                end: range.end,
                len: self.len,
            });
        }
        if range.is_empty() {
            let page = range.start >> self.shift;
            let local = range.start & self.mask;
            return Ok((page, local..local));
        }
        let p0 = range.start >> self.shift;
        let p1 = (range.end - 1) >> self.shift;
        if p0 != p1 {
            return Err(ColumnError::RangeCrossesPage {
                start: range.start,
                end: range.end,
                rows_per_page: self.rows_per_page,
            });
        }
        let local_start = range.start & self.mask;
        Ok((p0, local_start..local_start + range.len()))
    }

    fn validate_stride(&self, got: usize) -> Result<(), ColumnError> {
        if got != self.stride {
            return Err(ColumnError::StrideMismatch {
                expected: self.stride,
                got,
            });
        }
        Ok(())
    }

    #[inline]
    fn end_of_page(&self, start: usize) -> usize {
        (start | self.mask) + 1
    }
}

pub struct ArchetypeStorage {
    plan: Arc<ArchetypePlan>,
    entity_ids: PagedPool<EntityId>,
    columns: Vec<ComponentColumn>,
    index_by_component: HashMap<ComponentId, usize>,
    len: usize,
}

impl ArchetypeStorage {
    pub fn from_plan(plan: ArchetypePlan) -> Self {
        let rows_per_page = plan.rows_per_page.get();
        let columns: Vec<ComponentColumn> = plan
            .columns
            .iter()
            .cloned()
            .map(|col_plan| ComponentColumn::new(col_plan, rows_per_page))
            .collect();
        let index_by_component = columns
            .iter()
            .enumerate()
            .map(|(idx, col)| (col.plan.component_id, idx))
            .collect();

        Self {
            entity_ids: PagedPool::with_rows_per_page(rows_per_page),
            plan: Arc::new(plan),
            columns,
            index_by_component,
            len: 0,
        }
    }

    #[inline]
    pub fn plan(&self) -> &ArchetypePlan {
        self.plan.as_ref()
    }

    /// The plan to hold on to without a copy.
    pub(crate) fn shared_plan(&self) -> &Arc<ArchetypePlan> {
        &self.plan
    }

    #[inline]
    pub fn entity_count(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn columns(&self) -> &[ComponentColumn] {
        &self.columns
    }

    #[inline]
    pub fn rows_per_page(&self) -> usize {
        self.plan.rows_per_page.get()
    }

    pub fn entity_id_at(&self, gidx: usize) -> Result<EntityId, StorageError> {
        self.entity_ids
            .get(gidx)
            .map(|id| *id)
            .map_err(StorageError::EntityPool)
    }

    pub fn entity_ids_slice(&self, range: Range<usize>) -> Result<&[EntityId], StorageError> {
        self.entity_ids
            .slice_tile(range)
            .map_err(StorageError::EntityPool)
    }

    /// Every page of the `entity_ids` sidecar as its own slice.
    pub fn entity_id_pages(&self) -> Result<PagedSlices<'_, EntityId>, StorageError> {
        let rows_per_page = self.rows_per_page();
        let pages = (0..self.len)
            .step_by(rows_per_page)
            .map(|start| {
                let end = (start + rows_per_page).min(self.len);
                self.entity_ids_slice(start..end)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PagedSlices::new(pages, rows_per_page))
    }

    pub fn set_entity_id(&mut self, gidx: usize, entity_id: EntityId) -> Result<(), StorageError> {
        self.entity_ids
            .get_mut(gidx)
            .map(|slot| *slot = entity_id)
            .map_err(StorageError::EntityPool)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn column_mut(
        &mut self,
        component_id: ComponentId,
    ) -> Result<&mut ComponentColumn, StorageError> {
        let idx = self
            .index_by_component
            .get(&component_id)
            .copied()
            .ok_or(StorageError::ColumnMissing { component_id })?;
        Ok(&mut self.columns[idx])
    }

    pub fn columns_mut_pair(
        &mut self,
        a: ComponentId,
        b: ComponentId,
    ) -> Result<(&mut ComponentColumn, &mut ComponentColumn), StorageError> {
        if a == b {
            return Err(StorageError::DuplicateColumnRequest { component_id: a });
        }

        let idx_a = self
            .index_by_component
            .get(&a)
            .copied()
            .ok_or(StorageError::ColumnMissing { component_id: a })?;
        let idx_b = self
            .index_by_component
            .get(&b)
            .copied()
            .ok_or(StorageError::ColumnMissing { component_id: b })?;

        if idx_a < idx_b {
            let (left, right) = self.columns.split_at_mut(idx_b);
            Ok((&mut left[idx_a], &mut right[0]))
        } else {
            let (left, right) = self.columns.split_at_mut(idx_a);
            Ok((&mut right[0], &mut left[idx_b]))
        }
    }

    pub fn columns_mut_pair_with_read(
        &mut self,
        write_a: ComponentId,
        write_b: ComponentId,
        read: ComponentId,
    ) -> Result<(&mut ComponentColumn, &mut ComponentColumn, &ComponentColumn), StorageError> {
        if write_a == write_b {
            return Err(StorageError::DuplicateColumnRequest {
                component_id: write_a,
            });
        }
        if write_a == read || write_b == read {
            return Err(StorageError::DuplicateColumnRequest { component_id: read });
        }

        let idx_a =
            self.index_by_component
                .get(&write_a)
                .copied()
                .ok_or(StorageError::ColumnMissing {
                    component_id: write_a,
                })?;
        let idx_b =
            self.index_by_component
                .get(&write_b)
                .copied()
                .ok_or(StorageError::ColumnMissing {
                    component_id: write_b,
                })?;
        let idx_r = self
            .index_by_component
            .get(&read)
            .copied()
            .ok_or(StorageError::ColumnMissing { component_id: read })?;

        unsafe {
            let ptr = self.columns.as_mut_ptr();
            let col_a = &mut *ptr.add(idx_a);
            let col_b = &mut *ptr.add(idx_b);
            let col_r = &*ptr.add(idx_r);
            Ok((col_a, col_b, col_r))
        }
    }

    pub fn column(&self, component_id: ComponentId) -> Result<&ComponentColumn, StorageError> {
        let idx = self
            .index_by_component
            .get(&component_id)
            .copied()
            .ok_or(StorageError::ColumnMissing { component_id })?;
        Ok(&self.columns[idx])
    }

    pub fn alloc_row(&mut self, entity_id: EntityId) -> Result<usize, StorageError> {
        let gidx = self.entity_ids.alloc_one();
        for column in &mut self.columns {
            let col_gidx = column.alloc_one();
            debug_assert_eq!(gidx, col_gidx, "column allocation mismatch");
        }
        self.entity_ids.write_at(gidx, entity_id);
        self.len += 1;
        debug_assert_eq!(self.len, self.entity_ids.len_total());
        Ok(gidx)
    }

    /// Append `count` rows, the entities of which `entity` gives by row. The
    /// caller writes their values.
    pub fn alloc_bulk(&mut self, count: usize, mut entity: impl FnMut(usize) -> EntityId) {
        for row in self.len..self.len + count {
            let at = self.entity_ids.alloc_one();
            debug_assert_eq!(row, at, "entity id allocation mismatch");
            self.entity_ids.write_at(at, entity(row));
        }
        for column in &mut self.columns {
            column.alloc_bulk(count);
            debug_assert_eq!(column.len, self.len + count, "column allocation mismatch");
        }
        self.len += count;
    }

    /// Drop every row and keep the memory.
    pub fn clear(&mut self) {
        self.entity_ids.clear();
        self.columns.iter_mut().for_each(ComponentColumn::clear);
        self.len = 0;
    }

    /// Add rows at the end or drop rows from the end until there are `rows`.
    /// New rows hold no entity and no values yet: the caller writes both.
    pub(crate) fn resize(&mut self, rows: usize) -> Result<(), StorageError> {
        if rows > self.len {
            let more = rows - self.len;
            self.alloc_bulk(more, |_| EntityId::MAX);
        } else {
            // The highest rows, so no other row moves.
            for row in (rows..self.len).rev() {
                self.free_one_swap_remove(row, |_, _| {})?;
            }
        }
        Ok(())
    }

    pub fn write_component(
        &mut self,
        component_id: ComponentId,
        gidx: usize,
        current: &[u8],
        next: Option<&[u8]>,
    ) -> Result<(), StorageError> {
        let column = self.column_mut(component_id)?;
        column.write_cur_at(gidx, current)?;
        if let Some(next_bytes) = next {
            column.write_next_at(gidx, next_bytes)?;
        } else {
            column.copy_cur_to_next(gidx)?;
        }
        Ok(())
    }

    pub fn slice_rw(
        &mut self,
        component_id: ComponentId,
        range: Range<usize>,
    ) -> Result<(&[u8], &mut [u8]), StorageError> {
        let column = self.column_mut(component_id)?;
        column.slice_rw(range).map_err(StorageError::from)
    }

    pub fn swap_buffers(&mut self) {
        for column in &mut self.columns {
            column.swap_buffers();
        }
    }

    pub fn free_one_swap_remove(
        &mut self,
        gidx: usize,
        mut on_move: impl FnMut(usize, usize),
    ) -> Result<(), StorageError> {
        if gidx >= self.len {
            return Err(StorageError::IndexOutOfBounds {
                index: gidx,
                len: self.len,
            });
        }
        let mut moved = None;
        self.entity_ids
            .free_one_swap_remove(gidx, |from, to| moved = Some((from, to)))
            .map_err(StorageError::EntityPool)?;
        for column in &mut self.columns {
            if let Some((from, to)) = column.free_one_swap_remove(gidx)? {
                debug_assert!(moved.map_or(true, |m| m == (from, to)));
                moved = Some((from, to));
            }
        }
        if let Some((from, to)) = moved {
            on_move(from, to);
        }
        self.len -= 1;
        debug_assert_eq!(self.len, self.entity_ids.len_total());
        Ok(())
    }

    /// Remove the rows `gidxs` from the sidecar and every column with one
    /// swap-remove rule (highest row first, global last row moves into the hole).
    ///
    /// `gidxs` are ascending, each once. Afterwards `moves` holds one
    /// `(from, to)` per surviving entity whose row changed, with its row
    /// before and after the whole batch, in ascending `to` order.
    pub fn free_bulk_swap_remove(
        &mut self,
        gidxs: &[usize],
        moves: &mut Vec<(usize, usize)>,
    ) -> Result<(), StorageError> {
        moves.clear();
        self.entity_ids
            .free_bulk_swap_remove(gidxs, |from, to| moves.push((from, to)))
            .map_err(StorageError::EntityPool)?;
        for column in &mut self.columns {
            column.free_bulk_swap_remove(gidxs)?;
            debug_assert_eq!(column.len, self.entity_ids.len_total(), "rows of a column");
        }
        net_moves(moves);
        self.len = self.entity_ids.len_total();
        Ok(())
    }

    #[inline]
    pub fn current_buffer_index(&self) -> usize {
        0
    }

    #[inline]
    pub fn next_buffer_index(&self) -> usize {
        1
    }

    pub fn get_column_ptr_const(
        &self,
        component_id: ComponentId,
    ) -> Option<*const ComponentColumn> {
        self.index_by_component
            .get(&component_id)
            .map(|&idx| &self.columns[idx] as *const ComponentColumn)
    }

    pub fn get_column_ptr(&mut self, component_id: ComponentId) -> Option<*mut ComponentColumn> {
        self.index_by_component
            .get(&component_id)
            .map(|&idx| &mut self.columns[idx] as *mut ComponentColumn)
    }

    pub unsafe fn column_ptr_to_slice_const<'a, T: Component>(
        column_ptr: *const ComponentColumn,
        _buffer_index: usize,
    ) -> &'a [T] {
        let column = &*column_ptr;
        if column.page_count() > 1 {
            panic!(
                "columns! macro requires component '{}' to fit within a single page (found {} pages)",
                column.plan().meta.name,
                column.page_count()
            );
        }
        column
            .slice_read_typed::<T>(0..column.len)
            .unwrap_or_else(|err| panic!("failed to borrow column for read: {err}"))
    }

    pub unsafe fn column_ptr_to_slice<'a, T: Component>(
        column_ptr: *mut ComponentColumn,
        _buffer_index: usize,
    ) -> &'a mut [T] {
        let column = &mut *column_ptr;
        if column.page_count() > 1 {
            panic!(
                "columns_mut! macro requires component '{}' to fit within a single page (found {} pages)",
                column.plan().meta.name,
                column.page_count()
            );
        }
        let rows = 0..column.len;
        column
            .slice_write_typed::<T>(rows)
            .unwrap_or_else(|err| panic!("failed to borrow column for write: {err}"))
    }
}

/// Collapse the swap-remove moves of one batch, in the order they happened,
/// into one `(first row, final row)` per moved row, by ascending final row.
/// A batch can move a row twice (row 4 into 3, then row 3 into 0); only its
/// final row matters to callers.
fn net_moves(moves: &mut Vec<(usize, usize)>) {
    const MOVED_ON: usize = usize::MAX;
    // Highest row first: both `from` and `to` only go down, so the move that
    // filled a row is found by walking along.
    let mut earlier = 0;
    for i in 0..moves.len() {
        let from = moves[i].0;
        while moves[earlier].1 > from {
            earlier += 1;
        }
        if moves[earlier].1 == from {
            moves[i].0 = moves[earlier].0;
            moves[earlier].0 = MOVED_ON;
            earlier += 1;
        }
    }
    moves.retain(|&(from, _)| from != MOVED_ON);
    moves.reverse();
}

#[cfg(test)]
mod tests {
    use super::net_moves;

    /// Every set of rows that can leave a table of up to 10.
    #[test]
    fn every_moved_row_is_named_once_with_its_first_and_final_row() {
        for (rows, gone) in (1..=10).flat_map(|n| (0..1u32 << n).map(move |gone| (n, gone))) {
            let mut table: Vec<usize> = (0..rows).collect();
            let mut moves = Vec::new();
            for row in (0..rows).rev().filter(|row| gone >> row & 1 == 1) {
                let last = table.len() - 1;
                table.swap_remove(row);
                if row != last {
                    moves.push((last, row));
                }
            }
            net_moves(&mut moves);
            let now = table.iter().enumerate();
            let expected = now
                .filter(|(to, from)| to != *from)
                .map(|(to, &from)| (from, to));
            assert_eq!(moves, expected.collect::<Vec<_>>(), "{gone:b} of {rows}");
        }
    }
}
