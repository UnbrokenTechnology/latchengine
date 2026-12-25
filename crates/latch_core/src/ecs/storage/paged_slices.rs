//! Read-only view of one column buffer, page by page.

use super::archetype_storage::{BytePage, ComponentColumn};
use std::marker::PhantomData;
use std::ops::Index;

/// The pages of one column buffer, each borrowed as its own slice.
///
/// No slice crosses a page, so this keeps the engine rule that systems never
/// see a whole-archetype slice, while still letting a system read any row by
/// its global index (`gidx = page << shift | slot`). It looks at the pages
/// where they are: making one asks for no memory.
pub struct PagedSlices<'a, T> {
    pages: Pages<'a, T>,
    shift: u32,
    mask: usize,
    len: usize,
}

impl<'a, T> PagedSlices<'a, T> {
    /// `rows_per_page` must be a power of two and every page but the last
    /// full. The caller has checked that the pages hold `T`.
    pub(super) fn new(pages: &'a [BytePage], rows_per_page: usize) -> Self {
        debug_assert!(rows_per_page.is_power_of_two());
        debug_assert!(pages
            .iter()
            .rev()
            .skip(1)
            .all(|page| page.len() == rows_per_page));
        let last = pages.last().map_or(0, BytePage::len);
        Self {
            len: pages.len().saturating_sub(1) * rows_per_page + last,
            pages: Pages {
                pages,
                rows: PhantomData,
            },
            shift: rows_per_page.trailing_zeros(),
            mask: rows_per_page - 1,
        }
    }

    /// Total rows over all pages.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The row at global index `gidx`, or `None` past the end.
    #[inline]
    pub fn get(&self, gidx: usize) -> Option<&'a T> {
        self.pages.get(gidx >> self.shift)?.get(gidx & self.mask)
    }

    /// The per-page slices, in page order.
    #[inline]
    pub fn pages(&self) -> Pages<'a, T> {
        self.pages
    }

    /// Global index of the first row of page `page`.
    #[inline]
    pub fn page_start(&self, page: usize) -> usize {
        page << self.shift
    }
}

/// The slices of a [`PagedSlices`], as a list.
pub struct Pages<'a, T> {
    pages: &'a [BytePage],
    rows: PhantomData<&'a [T]>,
}

impl<T> Clone for Pages<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Pages<'_, T> {}

impl<'a, T> Pages<'a, T> {
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    #[inline]
    pub fn get(&self, page: usize) -> Option<&'a [T]> {
        self.pages.get(page).map(rows)
    }

    pub fn iter(&self) -> PageIter<'a, T> {
        PageIter {
            pages: self.pages.iter(),
            rows: PhantomData,
        }
    }
}

impl<'a, T> IntoIterator for Pages<'a, T> {
    type Item = &'a [T];
    type IntoIter = PageIter<'a, T>;
    fn into_iter(self) -> PageIter<'a, T> {
        self.iter()
    }
}

/// The slices of [`Pages`], in page order.
pub struct PageIter<'a, T> {
    pages: std::slice::Iter<'a, BytePage>,
    rows: PhantomData<&'a [T]>,
}

impl<T> Clone for PageIter<'_, T> {
    fn clone(&self) -> Self {
        Self {
            pages: self.pages.clone(),
            rows: PhantomData,
        }
    }
}

impl<'a, T> Iterator for PageIter<'a, T> {
    type Item = &'a [T];
    #[inline]
    fn next(&mut self) -> Option<&'a [T]> {
        self.pages.next().map(rows)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.pages.size_hint()
    }
}
impl<T> ExactSizeIterator for PageIter<'_, T> {}

#[inline]
fn rows<T>(page: &BytePage) -> &[T] {
    ComponentColumn::cast_bytes(page.slice_bytes(0, page.len()), page.len())
}

impl<T> Index<usize> for Pages<'_, T> {
    type Output = [T];
    #[inline]
    fn index(&self, page: usize) -> &[T] {
        rows(&self.pages[page])
    }
}
