//! Once warm, building and asking the views allocates nothing, and a tick
//! that uses them allocates no more than one that does not (issue #33).

mod common;

use common::query_scene::*;
use latch_core::ecs::query::*;
use latch_core::scheduler::*;
use latch_core::{Position, Velocity};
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

fn count(f: impl FnOnce()) -> usize {
    let before = COUNT.load(Relaxed);
    f();
    COUNT.load(Relaxed) - before
}

latch_core::define_range!(Look, 10 METERS);

fn schedule(look: bool) -> Schedule {
    let mut system = System::new("move").reads::<Velocity>().writes::<Position>();
    if look {
        system = system
            .queries::<Position, SpatialGrid>()
            .queries::<Position, Bvh>()
            .queries::<Faction, InvertedIndex>();
    }
    let system = system.each(move |chunk| {
        for (p, v) in chunk
            .write::<Position>()?
            .iter_mut()
            .zip(chunk.read::<Velocity>()?)
        {
            let mut seen = 0;
            if look {
                let ahead = Position {
                    x: p.x + 1_000_000,
                    ..*p
                };
                chunk
                    .query::<Position, SpatialGrid>()?
                    .for_each_near(*p, latch_core::distance!(Look, 0.3 METERS), |_| seen += 1);
                let bvh = chunk.query::<Position, Bvh>()?;
                bvh.for_each_near(*p, latch_core::distance!(Look, 0.1 METERS), |_| seen += 1);
                seen += bvh.first_hit(&Ray::within::<Look>(*p, ahead)).map_or(0, |_| 1);
                seen += chunk.query::<Faction, InvertedIndex>()?.get(1000).len() as i32 & 1;
            }
            p.x += v.x + (seen & 1);
            p.z += v.z;
        }
        Ok(())
    });
    let mut views = QueryViews::standard();
    views.register::<Faction, _>(InvertedIndex::default());
    Schedule::build_with_views(vec![system], views).unwrap()
}

// One test: another one running beside it would be counted too.
#[test]
fn nothing_is_allocated_once_warm() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        let things = things(1, 50_000, [3_000_000, 200_000, 3_000_000]);
        let world = world(&things);
        let (mut grid, mut bvh, mut index) = (
            SpatialGrid::new(100_000),
            Bvh::default(),
            InvertedIndex::default(),
        );
        let mut build = || {
            QueryView::<Position>::build(&mut grid, &ViewSource::of(&world)).unwrap();
            QueryView::<Position>::build(&mut bvh, &ViewSource::of(&world)).unwrap();
            QueryView::<Faction>::build(&mut index, &ViewSource::of(&world)).unwrap();
        };
        let cold = count(&mut build);
        (0..5).for_each(|_| build());
        let warm = count(|| (0..20).for_each(|_| build()));
        println!("three builds: {cold} allocations at first, {warm} in 20 more rounds");
        assert!(cold > 10);
        assert_eq!(warm, 0);

        let ticks = |look: bool| {
            let mut sim = Simulation::new(schedule(look), 0);
            for thing in &things {
                let v = Velocity::new(thing.at.z % 3_000, 0, thing.at.x % 3_000);
                sim.spawn(thing.key, builder(thing).with(v)).unwrap();
            }
            let inputs = TickInputs::new();
            (0..20).for_each(|_| sim.tick(&inputs).unwrap());
            count(|| (0..50).for_each(|_| sim.tick(&inputs).unwrap()))
        };
        let (without, with) = (ticks(false), ticks(true));
        println!("50 ticks: {without} allocations without views, {with} with");
        // Thread queues may still grow once in a while.
        assert!(with <= without + 5, "{with} against {without}");
    });
}
