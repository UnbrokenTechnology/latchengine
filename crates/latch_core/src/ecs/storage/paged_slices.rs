//! Read-only view of one column buffer as a list of per-page slices.

/// The pages of one column buffer, each borrowed as its own slice.
///
/// No slice crosses a page, so this keeps the engine rule that systems never
/// see a whole-archetype slice, while still letting a system read any row by
/// its global index (`gidx = page << shift | slot`).
pub struct PagedSlices<'a, T> {
    pages: Vec<&'a [T]>,
    shift: u32,
    mask: usize,
    len: usize,
}

impl<'a, T> PagedSlices<'a, T> {
    /// `rows_per_page` must be a power of two and every page but the last full.
    pub fn new(pages: Vec<&'a [T]>, rows_per_page: usize) -> Self {
        debug_assert!(rows_per_page.is_power_of_two());
        let len = pages.iter().map(|page| page.len()).sum();
        debug_assert!(pages
            .iter()
            .rev()
            .skip(1)
            .all(|page| page.len() == rows_per_page));
        Self {
            pages,
            shift: rows_per_page.trailing_zeros(),
            mask: rows_per_page - 1,
            len,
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
    pub fn pages(&self) -> &[&'a [T]] {
        &self.pages
    }

    /// Global index of the first row of page `page`.
    #[inline]
    pub fn page_start(&self, page: usize) -> usize {
        page << self.shift
    }
}
