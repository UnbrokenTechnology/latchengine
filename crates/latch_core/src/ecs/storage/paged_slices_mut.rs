//! Writable view of one column buffer, split into page-local tiles.

use super::TileMut;

/// The pages of one column buffer, each borrowed mutably as its own slice.
///
/// Pages are separate allocations, so holding all of them at once is safe.
/// `into_tiles` cuts them into tiles that never cross a page and can be handed
/// to different threads.
pub struct PagedSlicesMut<'a, T> {
    pages: Vec<&'a mut [T]>,
    shift: u32,
}

impl<'a, T> PagedSlicesMut<'a, T> {
    /// `rows_per_page` must be a power of two.
    pub fn new(pages: Vec<&'a mut [T]>, rows_per_page: usize) -> Self {
        debug_assert!(rows_per_page.is_power_of_two());
        Self {
            pages,
            shift: rows_per_page.trailing_zeros(),
        }
    }

    /// Total rows over all pages.
    pub fn len(&self) -> usize {
        self.pages.iter().map(|page| page.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Split every page into tiles of at most `tile_len` rows, in row order.
    pub fn into_tiles(self, tile_len: usize) -> Vec<TileMut<'a, T>> {
        let tile_len = tile_len.max(1);
        let shift = self.shift;
        let mut tiles = Vec::new();
        for (page_idx, page) in self.pages.into_iter().enumerate() {
            let page_start = page_idx << shift;
            for (chunk_idx, rows) in page.chunks_mut(tile_len).enumerate() {
                tiles.push(TileMut {
                    start: page_start + chunk_idx * tile_len,
                    rows,
                });
            }
        }
        tiles
    }
}
