//! Writable view of one column buffer, split into page-local tiles.

use super::archetype_storage::{BytePage, ComponentColumn};
use super::TileMut;
use rayon::prelude::*;
use std::marker::PhantomData;

/// The pages of one column buffer, each borrowed mutably as its own slice.
///
/// Pages are separate allocations, so holding all of them at once is safe.
/// Tiles never cross a page and can be handed to different threads. Making
/// this and its tiles asks for no memory.
pub struct PagedSlicesMut<'a, T> {
    pages: &'a mut [BytePage],
    shift: u32,
    rows: PhantomData<&'a mut [T]>,
}

impl<'a, T> PagedSlicesMut<'a, T> {
    /// `rows_per_page` must be a power of two. The caller has checked that
    /// the pages hold `T`.
    pub(super) fn new(pages: &'a mut [BytePage], rows_per_page: usize) -> Self {
        debug_assert!(rows_per_page.is_power_of_two());
        Self {
            pages,
            shift: rows_per_page.trailing_zeros(),
            rows: PhantomData,
        }
    }

    /// Total rows over all pages.
    pub fn len(&self) -> usize {
        self.pages.iter().map(|page| page.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every page split into tiles of at most `tile_len` rows, in row order.
    pub fn into_tiles(self, tile_len: usize) -> impl Iterator<Item = TileMut<'a, T>> {
        let (tile_len, shift) = (tile_len.max(1), self.shift);
        let pages = self.pages.iter_mut().enumerate();
        pages.flat_map(move |(page, rows)| {
            let tiles = rows_mut(rows).chunks_mut(tile_len).enumerate();
            tiles.map(move |(tile, rows)| TileMut {
                start: (page << shift) + tile * tile_len,
                rows,
            })
        })
    }

    /// Every page as one tile, for different threads.
    pub fn into_par_pages(self) -> impl IndexedParallelIterator<Item = TileMut<'a, T>>
    where
        T: Send,
    {
        let shift = self.shift;
        let pages = self.pages.par_iter_mut().enumerate();
        pages.map(move |(page, rows)| TileMut {
            start: page << shift,
            rows: rows_mut(rows),
        })
    }
}

fn rows_mut<T>(page: &mut BytePage) -> &mut [T] {
    let rows = page.len();
    ComponentColumn::cast_bytes_mut(page.slice_bytes_mut(0, rows), rows)
}
