//! How often a tick asks the system for memory once the world has been
//! running for a while. The aim is never; until then each scene has a limit
//! that may only go down.

mod common;

use common::mixed_scene::*;
use common::sand_scene::{params, Sand, DIAMETER};
use latch_core::collision::RegionResolver;
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{
    History, Key, Schedule, Simulation, System, TickInputs, ROLLBACK_TICKS,
};
use latch_core::{Game, Position, Velocity};
use std::alloc::{GlobalAlloc, Layout, System as Heap};
use std::collections::VecDeque;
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
        let (x, z) = (
            (row % 10) as i32 * (length as i32 + 3),
            (row / 10) as i32 * 4,
        );
        for k in 0..length {
            let key = (row * length + k) as u64;
            let pos = [(x + k as i32) * DIAMETER, DIAMETER / 2, z * DIAMETER];
            let vel = [0, 0, 100 + (row % 7) as i16 * 10];
            scene
                .balls
                .push(Ball::new(key, pos, DIAMETER, [1, 5][k % 2]).moving(vel));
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
    for _ in 0..30 {
        tick();
    }
    (0..20).map(|_| tick()).max().unwrap()
}

/// Allocations of keeping the state before each tick, and of going back by
/// 1 to 16 ticks, once the window of kept ticks is full. Without those of
/// the ticks themselves. Entities come and go meanwhile.
fn rollback() -> (usize, usize) {
    let walk = System::new("walk")
        .reads::<Velocity>()
        .writes::<Position>()
        .each(|c| {
            let (velocities, positions) = (c.read::<Velocity>()?, c.write::<Position>()?);
            positions
                .iter_mut()
                .zip(velocities)
                .for_each(|(p, v)| p.x += v.x);
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![walk]).unwrap(), 1);
    let at = |i: u64| Position {
        x: i as i32,
        y: 0,
        z: 0,
    };
    let walker = |i: u64| {
        EntityBuilder::new()
            .with(at(i))
            .with(Velocity::new(i as i32 % 9, 0, 0))
    };
    for i in 0..5_000 {
        sim.spawn(Key(i), walker(i)).unwrap();
        sim.spawn(Key(10_000 + i), EntityBuilder::new().with(at(i)))
            .unwrap();
    }
    let mut history = History::new();
    let (mut keeping, mut going_back) = (0, 0);
    let mut newest = 0;
    for round in 0..60 {
        let back = if round < 4 {
            ROLLBACK_TICKS
        } else {
            1 + round * 7 % ROLLBACK_TICKS
        };
        let before = COUNT.load(Relaxed);
        if history.holds(newest - back.min(newest)) {
            history.rewind(&mut sim, newest - back.min(newest)).unwrap();
        }
        let after = COUNT.load(Relaxed);
        going_back += if round < 30 { 0 } else { after - before };
        newest = newest.max(sim.tick_number()) + 1;
        while sim.tick_number() <= newest {
            let before = COUNT.load(Relaxed);
            history.record(&sim);
            keeping += if round < 30 {
                0
            } else {
                COUNT.load(Relaxed) - before
            };
            // The world is at times a third bigger.
            let tick = sim.tick_number();
            for i in 20_000..23_000 {
                match tick % 6 {
                    1 => sim.spawn(Key(i), walker(i)).unwrap(),
                    4 => sim.despawn(Key(i)).unwrap(),
                    _ => {}
                }
            }
            sim.tick(&TickInputs::new()).unwrap();
        }
    }
    (keeping, going_back)
}

/// Allocations of handing the state to a client that shows it for three
/// ticks and lets go of it.
fn publishing() -> usize {
    let mut game = Game::new();
    for i in 0..5_000 {
        let at = Position {
            x: i as i32,
            y: 0,
            z: 0,
        };
        game.spawn(
            Key(i),
            EntityBuilder::new().with(at).with(Velocity::new(1, 0, 0)),
        )
        .unwrap();
    }
    let mut shown = VecDeque::new();
    let mut most = 0;
    for tick in 0..60 {
        game.step().unwrap();
        let before = COUNT.load(Relaxed);
        let state = game.publish();
        most = if tick < 30 {
            0
        } else {
            most.max(COUNT.load(Relaxed) - before)
        };
        shown.push_back(state);
        if shown.len() > 3 {
            shown.pop_front();
        }
    }
    most
}

// One test: another one running beside it would be counted too.
#[test]
fn a_warm_tick_stays_below_its_limit_and_going_back_asks_for_nothing() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    pool.install(|| {
        let loose = most_per_tick(&rows(100, 10, false));
        let linked = most_per_tick(&rows(100, 10, true));
        println!("1,000 spheres: {loose} allocations per tick, linked in chains of 10: {linked}");
        assert!(
            loose <= 200,
            "{loose} allocations per tick with loose spheres"
        );
        assert!(
            linked <= 60,
            "{linked} allocations per tick with linked spheres"
        );
        assert_eq!(
            rollback(),
            (0, 0),
            "allocations of keeping states and of going back"
        );
        // The list of events.
        assert_eq!(publishing(), 1, "allocations of publishing a state");
    });
}
