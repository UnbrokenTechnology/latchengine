//! A run of blocks in one block row whose grains one worker solves.

/// Blocks `bx0..bx1` of block row `by`, owning sorted grains `start..end`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub by: u32,
    pub bx0: u32,
    pub bx1: u32,
    pub start: usize,
    pub end: usize,
}

impl Region {
    #[inline]
    pub fn len(&self) -> usize {
        self.end - self.start
    }
}
