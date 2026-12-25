//! A server that has warmed up asks for no memory in a tick: not one time,
//! whether inputs come on time or late, and on every one of its threads.

use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Key, Schedule, Simulation, System};
use latch_core::{Game, Position, Velocity};
use latch_net::in_process;
use latch_net::intents::Sources;
use latch_net::server::{Authority, Server};
use latch_net::transport::ClientEnd;
use std::alloc::{GlobalAlloc, Layout, System as Heap};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[path = "common/server_scene.rs"]
mod server_scene;
use server_scene::*;

struct Counting;
thread_local!(static COUNT: Cell<usize> = const { Cell::new(0) });

static TOTAL: AtomicUsize = AtomicUsize::new(0);

fn count() {
    TOTAL.fetch_add(1, Relaxed);
    let _ = COUNT.try_with(|c| c.set(c.get() + 1));
}

// SAFETY: every call goes to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's promise, passed on.
        unsafe { Heap.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: the caller's promise, passed on.
        unsafe { Heap.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller's promise, passed on.
        unsafe { Heap.realloc(at, layout, size) }
    }
}

#[global_allocator]
static HEAP: Counting = Counting;

/// Allocations of the ticks after a warm-up, every input `late` ticks late.
fn small_game(late: u64) -> usize {
    let (server, mut client) = in_process::pair();
    let mut authority = authority(server);
    let script = script(5);
    let (mut allocations, mut events) = (0, 0);
    for tick in 0..10 * TICKS {
        // The client's own message is not the server's.
        if let Some(at) = tick.checked_sub(late) {
            let goal = script[(at % TICKS) as usize];
            client.send(packet(at, goal)).unwrap();
        }
        let before = COUNT.get();
        authority.step().unwrap();
        // Long enough for the first of everything: a jump, a landing, a
        // pickup that is gone.
        if tick >= 4 * TICKS {
            allocations += COUNT.get() - before;
        }
        while let Ok(Some(shown)) = client.receive() {
            if tick >= 4 * TICKS {
                let corrected = shown.corrected.iter().map(|(_, events)| events.len());
                events += shown.state.events().len() + corrected.sum::<usize>();
            }
        }
    }
    assert_eq!(authority.refused(), 0);
    assert_eq!(authority.game.rollbacks().count > 20, late > 0);
    assert!(events >= 20, "only {events} events");
    allocations
}

/// Allocations of a whole program that runs a server on its own clock, with
/// more bodies than one thread moves.
fn many_bodies() -> usize {
    let walk = System::new("walk")
        .reads::<Velocity>()
        .writes::<Position>()
        .each(|c| {
            for (p, v) in c.write::<Position>()?.iter_mut().zip(c.read::<Velocity>()?) {
                p.x += v.x;
            }
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![walk]).unwrap(), 1);
    for i in 0..50_000 {
        let at = Position { x: i, y: 0, z: 0 };
        let body = EntityBuilder::new().with(at);
        let body = body.with(Velocity::new(i % 7, 0, 0));
        sim.spawn(Key(i as u64), body).unwrap();
    }
    let (link, _client) = in_process::pair();
    let game = Game::from_simulation(sim);
    let mut authority = Authority::new(game, Sources::default(), Vec::new(), link);
    static WARM: AtomicUsize = AtomicUsize::new(0);
    static END: AtomicUsize = AtomicUsize::new(0);
    authority.observe(|tick, _| match tick {
        100 => WARM.store(TOTAL.load(Relaxed), Relaxed),
        200 => END.store(TOTAL.load(Relaxed), Relaxed),
        _ => {}
    });
    let server = Server::start_for(authority, 202).unwrap();
    while !server.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    server.stop().unwrap();
    END.load(Relaxed) - WARM.load(Relaxed)
}

// One test: another one running beside it would be counted too.
#[test]
fn a_warm_server_asks_for_no_memory() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    pool.unwrap().install(|| {
        for late in [0, 1, 5, 12] {
            assert_eq!(small_game(late), 0, "inputs {late} ticks late");
        }
    });
    assert_eq!(many_bodies(), 0, "50,000 bodies on every thread");
}
