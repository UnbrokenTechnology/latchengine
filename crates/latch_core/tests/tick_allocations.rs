//! How often a tick asks the system for memory once the world has been
//! running for a while. The aim is never; until then each scene has a limit
//! that may only go down.

mod common;

use common::mixed_scene::*;
use common::sand_scene::{params, Sand, DIAMETER};
use latch_core::collision::RegionResolver;
use latch_core::scheduler::Key;
use std::alloc::{GlobalAlloc, Layout, System as Heap};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: passes every call on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.fetch_add(1, Relaxed);
        unsafe { Heap.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { Heap.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        COUNT.fetch_add(1, Relaxed);
        unsafe { Heap.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static HEAP: Counting = Counting;

/// Rows of `length` touching spheres on the floor, all moving, each row held
/// together by links or loose. The rows are too far apart to touch.
fn rows(rows: usize, length: usize, linked: bool) -> MixedScene {
    let mut scene = MixedScene::default();
    for row in 0..rows {
        let (x, z) = ((row % 10) as i32 * (length as i32 + 3), (row / 10) as i32 * 4);
        for k in 0..length {
            let key = (row * length + k) as u64;
            let pos = [(x + k as i32) * DIAMETER, DIAMETER / 2, z * DIAMETER];
            let vel = [0, 0, 100 + (row % 7) as i16 * 10];
            scene.balls.push(Ball::new(key, pos, DIAMETER, [1, 5][k % 2]).moving(vel));
            if linked && k > 0 {
                scene.link(Key(key - 1), Key(key), DIAMETER);
            }
        }
    }
    scene
}

/// The most allocations of a tick, after 30 to warm up.
fn most_per_tick(scene: &MixedScene) -> usize {
    let mut world = scene.world(1);
    let mut resolver = RegionResolver::new(params(1_000 * DIAMETER), order_free(10));
    let mut tick = || {
        let before = COUNT.load(Relaxed);
        resolver.run::<Sand>(&mut world).unwrap();
        world.swap_buffers();
        COUNT.load(Relaxed) - before
    };
    (0..30).for_each(|_| drop(tick()));
    (0..20).map(|_| tick()).max().unwrap()
}

// One test: another one running beside it would be counted too.
#[test]
fn a_warm_tick_stays_below_its_limit() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    pool.install(|| {
        let loose = most_per_tick(&rows(100, 10, false));
        let linked = most_per_tick(&rows(100, 10, true));
        println!("1,000 spheres: {loose} allocations per tick, linked in chains of 10: {linked}");
        assert!(loose <= 200, "{loose} allocations per tick with loose spheres");
        assert!(linked <= 60, "{linked} allocations per tick with linked spheres");
    });
}
