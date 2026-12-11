use super::PoolError;
use std::{mem::MaybeUninit, ops::Range, ptr};

pub struct Page<T> {
    buf: Box<[MaybeUninit<T>]>,
    len: usize,
}

impl<T> Page<T> {
    pub fn with_capacity(rows: usize) -> Self {
        let mut vec: Vec<MaybeUninit<T>> = Vec::with_capacity(rows);
        unsafe {
            vec.set_len(rows);
        }
        Self {
            buf: vec.into_boxed_slice(),
            len: 0,
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        unsafe {
            for i in 0..self.len {
                self.buf[i].assume_init_drop();
            }
        }
        self.len = 0;
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        self.len == self.capacity()
    }

    #[inline]
    pub fn alloc_one(&mut self) -> Option<usize> {
        if self.len < self.capacity() {
            let idx = self.len;
            self.len += 1;
            Some(idx)
        } else {
            None
        }
    }

    #[inline]
    pub fn alloc_bulk(&mut self, n: usize) -> Option<Range<usize>> {
        let new_len = self.len.checked_add(n)?;
        if new_len <= self.capacity() {
            let start = self.len;
            self.len = new_len;
            Some(start..new_len)
        } else {
            None
        }
    }

    #[inline]
    pub fn write_at(&mut self, idx: usize, val: T) {
        debug_assert!(idx < self.len);
        unsafe {
            ptr::write(self.buf[idx].as_mut_ptr(), val);
        }
    }

    #[inline]
    pub fn get(&self, idx: usize) -> Result<&T, PoolError> {
        if idx >= self.len {
            return Err(PoolError::IndexOutOfBounds {
                index: idx,
                len: self.len,
            });
        }
        Ok(unsafe {
            // SAFETY: index bounds checked above and entries 0..len are initialized.
            &*self.buf[idx].as_ptr()
        })
    }

    #[inline]
    pub fn get_mut(&mut self, idx: usize) -> Result<&mut T, PoolError> {
        if idx >= self.len {
            return Err(PoolError::IndexOutOfBounds {
                index: idx,
                len: self.len,
            });
        }
        Ok(unsafe {
            // SAFETY: index bounds checked above and entries 0..len are initialized.
            &mut *self.buf[idx].as_mut_ptr()
        })
    }

    pub fn slice(&self, range: Range<usize>) -> Result<&[T], PoolError> {
        ensure_range(range.clone(), self.len)?;
        Ok(unsafe {
            std::slice::from_raw_parts(self.buf.as_ptr().add(range.start) as *const T, range.len())
        })
    }

    pub fn slice_mut(&mut self, range: Range<usize>) -> Result<&mut [T], PoolError> {
        ensure_range(range.clone(), self.len)?;
        Ok(unsafe {
            std::slice::from_raw_parts_mut(
                self.buf.as_mut_ptr().add(range.start) as *mut T,
                range.len(),
            )
        })
    }

    /// Remove the last initialized item and return it.
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(unsafe {
            // SAFETY: entry `len` was initialized and is now outside 0..len, so it is
            // read exactly once and never dropped by the page.
            self.buf[self.len].assume_init_read()
        })
    }
}

impl<T> Drop for Page<T> {
    fn drop(&mut self) {
        unsafe {
            for i in 0..self.len {
                self.buf[i].assume_init_drop();
            }
        }
    }
}

fn ensure_range(range: Range<usize>, len: usize) -> Result<(), PoolError> {
    if range.start > range.end || range.end > len {
        return Err(PoolError::RangeOutOfBounds {
            start: range.start,
            end: range.end,
            len,
        });
    }
    Ok(())
}
