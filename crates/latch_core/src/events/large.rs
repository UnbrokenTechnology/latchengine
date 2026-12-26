//! Events too large to be kept in place. Every copy of one shares a block
//! of memory, and a block that nobody reads any more holds the next event.
use super::Event;
use std::{
    alloc::{alloc, handle_alloc_error, Layout},
    any::Any,
    ptr::NonNull,
    sync::{
        atomic::{fence, AtomicUsize, Ordering},
        Mutex, MutexGuard, PoisonError,
    },
};

/// One event value and how many copies share it. Never freed.
struct Block {
    users: AtomicUsize,
    class: u32,
    value: NonNull<u8>,
}

/// Blocks nobody uses, all of one size. Shared by all threads: an event is
/// made on one and its last copy often goes on another.
struct Shelf {
    free: Vec<NonNull<Block>>,
    made: usize,
}
// SAFETY: a block on a shelf belongs to nobody but the shelf.
unsafe impl Send for Shelf {}

/// One shelf for every power of two.
static SHELVES: [Mutex<Shelf>; usize::BITS as usize] = [const {
    Mutex::new(Shelf {
        free: Vec::new(),
        made: 0,
    })
}; usize::BITS as usize];

/// Every change under this lock leaves the shelf whole.
fn shelf(class: u32) -> MutexGuard<'static, Shelf> {
    let shelf = SHELVES[class as usize].lock();
    shelf.unwrap_or_else(PoisonError::into_inner)
}

/// A block of `1 << class` bytes, aligned to as many.
fn take(class: u32) -> NonNull<Block> {
    let mut shelf = shelf(class);
    if let Some(block) = shelf.free.pop() {
        return block;
    }
    // Room for every block of this size at once, so that giving one back
    // never asks for memory.
    shelf.made += 1;
    let made = shelf.made;
    shelf.free.reserve(made);
    let size = 1usize << class;
    let layout = Layout::from_size_align(size, size).expect("a power of two");
    // SAFETY: the size is not zero.
    let Some(value) = NonNull::new(unsafe { alloc(layout) }) else {
        handle_alloc_error(layout)
    };
    NonNull::from(Box::leak(Box::new(Block {
        users: AtomicUsize::new(0),
        class,
        value,
    })))
}

pub(super) struct Large {
    block: NonNull<Block>,
    read: fn(&NonNull<u8>) -> &(dyn Any + Send + Sync),
}
// SAFETY: the value is `Send + Sync` (`Event` asks for it) and is only read
// while it is shared; the count is atomic.
unsafe impl Send for Large {}
// SAFETY: as above.
unsafe impl Sync for Large {}

impl Large {
    pub(super) fn new<E: Event>(event: E) -> Self {
        let size = size_of::<E>().max(align_of::<E>());
        let block = take(size.next_power_of_two().trailing_zeros());
        // SAFETY: `take` gave a live block that nobody else uses, with room
        // and alignment for an `E`.
        unsafe {
            let block = block.as_ref();
            block.value.cast::<E>().write(event);
            block.users.store(1, Ordering::Relaxed);
        }
        Self {
            block,
            read: |value| {
                // SAFETY: only called with the value of the same `Large`,
                // which is an `E` (written above) for as long as it lives.
                unsafe { value.cast::<E>().as_ref() }
            },
        }
    }

    fn block(&self) -> &Block {
        // SAFETY: blocks are never freed, and this one is ours while we count.
        unsafe { self.block.as_ref() }
    }

    pub(super) fn get(&self) -> &(dyn Any + Send + Sync) {
        (self.read)(&self.block().value)
    }
}

impl Clone for Large {
    fn clone(&self) -> Self {
        // As in `Arc`: whoever copies holds one already.
        self.block().users.fetch_add(1, Ordering::Relaxed);
        Self { ..*self }
    }
}

impl Drop for Large {
    fn drop(&mut self) {
        let block = self.block();
        if block.users.fetch_sub(1, Ordering::Release) == 1 {
            // See everything the other users did before the value goes. An
            // event is `Copy`: there is nothing to drop.
            fence(Ordering::Acquire);
            shelf(block.class).free.push(self.block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    struct Big([u64; 40]);
    impl Event for Big {
        const KIND: &'static str = "large.Big";
    }

    /// Copies read and let go of on several threads: every value stays whole
    /// and every block comes back once.
    #[test]
    fn blocks_are_shared_and_come_back() {
        const EACH: u64 = 200;
        let class = size_of::<Big>().next_power_of_two().trailing_zeros();
        for round in 0..50u64 {
            let events: Vec<_> = (0..EACH)
                .map(|i| Large::new(Big([round ^ i; 40])))
                .collect();
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    let copies = events.clone();
                    scope.spawn(move || {
                        for (i, copy) in copies.into_iter().enumerate() {
                            let big: &Big = copy.get().downcast_ref().unwrap();
                            assert_eq!(big.0, [round ^ i as u64; 40]);
                        }
                    });
                }
                drop(events);
            });
        }
        let shelf = shelf(class);
        assert_eq!(
            (shelf.made, shelf.free.len()),
            (EACH as usize, EACH as usize)
        );
        let mut free = shelf.free.clone();
        free.sort_unstable();
        free.dedup();
        assert_eq!(free.len(), EACH as usize);
    }
}
