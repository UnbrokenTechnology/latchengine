//! Once a physics scene has been run, running it again asks the system for
//! no memory at all: the resolver keeps what the first run needed.

mod common;

use common::keyed_pile::{jittered_grains, keyed_world};
use common::locked_scene::{locked_config, lower_floor};
use common::mixed_scene::{mixed_pile, order_free, MixedScene};
use common::sand_scene::{params, Sand, Vel, DIAMETER};
use latch_core::collision::{RegionResolver, ResolverConfig, ResolverStats, SphereBody, SphereParams};
use latch_core::ecs::World;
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

/// Ticks of a run. Halfway through the floor drops away.
const TICKS: usize = 160;

/// What happened in a run, so that a scene in which nothing does is noticed.
#[derive(Debug, Default, PartialEq)]
struct Seen {
    contacts: u64,
    asleep: usize,
    woken: usize,
    fast: usize,
    falling: usize,
}

/// Allocations of a third run of the same scene with the same resolver.
fn third_run(params: SphereParams, config: ResolverConfig, scene: impl Fn() -> World) -> (usize, Seen) {
    let mut resolver = RegionResolver::new(params, config);
    let mut run = || {
        let mut world = scene();
        resolver.set_params(params);
        let mut seen = Seen::default();
        let mut count = 0;
        for tick in 0..TICKS {
            let before = COUNT.load(Relaxed);
            if tick == TICKS / 2 {
                lower_floor(&mut resolver, 4);
            }
            let stats: ResolverStats = resolver.run::<Sand>(&mut world).unwrap();
            world.swap_buffers();
            count += COUNT.load(Relaxed) - before;
            seen.contacts += stats.contacts;
            seen.asleep = seen.asleep.max(stats.asleep);
            seen.woken += stats.woken;
            seen.fast = seen.fast.max(stats.fast_grains);
            seen.falling = seen.falling.max(stats.falling);
        }
        (count, seen)
    };
    run();
    run();
    run()
}

/// Spheres of many sizes and masses that fall on each other, some of them
/// thrown hard, over a plate that never moves.
fn heap() -> MixedScene {
    let mut scene = mixed_pile(900, [-14_000, 1_000, -14_000], [14_000, 14_000], 3);
    for ball in scene.balls.iter_mut().step_by(11) {
        ball.vel = [0, -4_000, 900];
    }
    scene.balls[5].body.mass = SphereBody::IMMOVABLE;
    for pair in 0..20 {
        let (a, b) = (300 + 2 * pair, 301 + 2 * pair);
        let apart = common::mixed_scene::distance(
            common::sand_scene::Pos::at(scene.balls[a].pos),
            common::sand_scene::Pos::at(scene.balls[b].pos),
        );
        scene.link(Key(a as u64), Key(b as u64), apart as i32);
    }
    scene
}

/// Equal spheres dropped on each other, a few of them as fast as bullets.
/// `scattered`: far apart, so that most fall asleep one by one.
fn sand(scattered: bool) -> World {
    let mut grains = jittered_grains(12, 12, if scattered { 2 } else { 8 }, 300);
    if scattered {
        grains.iter_mut().for_each(|(_, pos)| (pos.x, pos.z) = (pos.x * 5, pos.z * 5));
    }
    let mut world = keyed_world(&grains, 1);
    for (n, (key, mut pos)) in grains.into_iter().step_by(150).enumerate() {
        pos.y += 40 * DIAMETER;
        let vel = Vel { x: 3_000 * n as i16, y: -25_000, ..Vel::ZERO };
        latch_core::spawn!(world, Key(100_000 + key.0), pos, vel);
    }
    world
}

// One test: another one running beside it would be counted too.
#[test]
fn a_scene_run_again_asks_for_no_memory() {
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let check = |name: &str, params, config, scene: &dyn Fn() -> World| {
                let (count, seen) = third_run(params, config, scene);
                println!("{threads} threads, {name}: {count} allocations, {seen:?}");
                assert_eq!(count, 0, "{name} on {threads} threads");
                assert!(seen.contacts > 1_000 && seen.asleep > 100, "{name}: {seen:?}");
                seen
            };
            let (narrow, wide) = (params(14_000), params(70_000));
            let heap = heap();
            assert!(check("mixed heap, order-free", narrow, order_free(10), &|| heap.world(1)).woken > 0);
            for (name, scattered, params) in [("pile", false, narrow), ("scattered", true, wide)] {
                check(&format!("{name}, order-free"), params, order_free(10), &|| sand(scattered));
                let seen = check(&format!("{name}, default"), params, ResolverConfig::default(), &|| sand(scattered));
                assert!(seen.fast > 0);
                let seen = check(&format!("{name}, locked"), params, locked_config(), &|| sand(scattered));
                assert!(seen.falling > 0);
            }
        });
    }
}
