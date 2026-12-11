//! A page-local run of rows handed to one worker.

/// Rows `start..start + rows.len()` of one page of a column buffer.
pub struct TileMut<'a, T> {
    /// Global index of `rows[0]`.
    pub start: usize,
    pub rows: &'a mut [T],
}
