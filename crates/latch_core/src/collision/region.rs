//! A run of blocks along x whose grains one worker solves.

/// Blocks `bx0..bx1` of the block row `(by, bz)`, owning sorted grains `start..end`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub by: u32,
    pub bz: u32,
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
