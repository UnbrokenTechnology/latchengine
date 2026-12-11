//! Lets several threads fill different slots of one slice.

use std::marker::PhantomData;

/// Shared write access to a slice whose slots the caller hands out to
/// threads so that no slot is written twice.
pub(crate) struct DisjointWriter<'a, T> {
    ptr: *mut T,
    len: usize,
    _slice: PhantomData<&'a mut [T]>,
}

// SAFETY: the writer only moves `T` values into slots; callers guarantee no
// two threads write the same slot (see `write`), so sharing it is like
// handing each thread its own `&mut T`.
unsafe impl<T: Send> Send for DisjointWriter<'_, T> {}
unsafe impl<T: Send> Sync for DisjointWriter<'_, T> {}

impl<'a, T> DisjointWriter<'a, T> {
    pub fn new(slice: &'a mut [T]) -> Self {
        Self {
            ptr: slice.as_mut_ptr(),
            len: slice.len(),
            _slice: PhantomData,
        }
    }

    /// Store `value` at `index`. Panics if `index` is out of bounds.
    ///
    /// # Safety
    /// While this writer lives, no other call may write `index`.
    #[inline]
    pub unsafe fn write(&self, index: usize, value: T) {
        assert!(index < self.len, "slot {index} out of bounds for {}", self.len);
        // SAFETY: in bounds (checked above); exclusive per the caller's contract.
        unsafe { self.ptr.add(index).write(value) };
    }
}
