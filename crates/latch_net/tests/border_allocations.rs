//! Two servers use the same memory every tick: once warm, they ask for
//! none, though entities change server, the number of copies goes up and
//! down and inputs come late.

use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Schedule, Simulation, System};
use latch_core::{Game, Key, Position, Velocity};
use latch_net::authority::AuthorityMap;
use latch_net::exchange::{BorderExchange, Traffic};
use latch_net::in_process::{peers, PeerSide};
use latch_net::territory::Territory;
use latch_net::NodeId;
use std::alloc::{GlobalAlloc, Layout, System as Heap};
use std::cell::Cell;

struct Counting;
thread_local!(static COUNT: Cell<usize> = const { Cell::new(0) });

fn count() {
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

/// Ticks after which every body is back where it was.
const ROUND: i32 = 16;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Pace {
    step: i32,
    at: i32,
}
latch_core::define_component!(Pace { step, at }, "border_allocations.Pace");

/// Bodies that walk to and fro across the border, in step. Every fourth is
/// of another archetype.
fn world(east: bool) -> Simulation {
    let walk = System::new("walk")
        .writes::<Position>()
        .writes::<Pace>()
        .each(|c| {
            let (positions, paces) = (c.write::<Position>()?, c.write::<Pace>()?);
            for (p, pace) in positions.iter_mut().zip(paces) {
                let out = pace.at < ROUND / 2;
                p.x += if out { pace.step } else { -pace.step };
                pace.at = (pace.at + 1) % ROUND;
            }
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![walk]).unwrap(), 1);
    for i in 0..2_000 {
        let x = i * 100 - 100_000;
        if (x >= 0) != east {
            continue;
        }
        let step = if x < 0 { 1_000 } else { -700 };
        let mut body = EntityBuilder::new()
            .with(Position { x, y: 0, z: 1_000 })
            .with(Pace { step, at: 0 });
        if i % 4 == 0 {
            body = body.with(Velocity::new(i, 0, 0));
        }
        sim.spawn(Key(i as u64), body).unwrap();
    }
    sim
}

/// Allocations of whole ticks, and what was exchanged in them, after the
/// warm-up. Every tick has an input, and some of them come late.
fn serve(me: u64, link: PeerSide) -> (usize, Traffic) {
    let mut game = Game::from_simulation(world(me == 1));
    let map = AuthorityMap::two_cells(NodeId(0), NodeId(1));
    let links = [(NodeId(1 - me), link)];
    let border = BorderExchange::new(NodeId(me), Territory::new(map, 3_000), links);
    let meter = border.traffic();
    game.join(border);
    let (mut allocations, mut warm) = (0, Traffic::default());
    for tick in 0..16 * ROUND {
        if tick == 8 * ROUND {
            (allocations, warm) = (0, meter.read());
        }
        let before = COUNT.get();
        // Near the border, given to whichever server.
        let (walker, now) = (Key(980 + 4 * me), tick as u64);
        game.input(walker, Velocity::new(tick, 0, 0));
        if tick % 3 == 0 && tick > 20 {
            let late = now - 3 - now % 7;
            game.input_at(late, walker, Velocity::new(-tick, 0, 0))
                .unwrap();
        }
        game.step().unwrap();
        allocations += COUNT.get() - before;
    }
    assert!(game.rollbacks().count > 20);
    let mut sent = meter.read();
    sent.handed_out -= warm.handed_out;
    sent.copies_out -= warm.copies_out;
    (allocations, sent)
}

#[test]
fn warm_servers_that_share_a_world_ask_for_no_memory() {
    let (a, b) = peers();
    let servers = std::thread::scope(|scope| {
        // Each on the one thread of its own pool: all it does is counted,
        // and handing work to the pool is not.
        let run = |me, link| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build();
            pool.unwrap().install(|| serve(me, link))
        };
        let (a, b) = (
            scope.spawn(move || run(0, a)),
            scope.spawn(move || run(1, b)),
        );
        [a.join().unwrap(), b.join().unwrap()]
    });
    for (allocations, sent) in servers {
        assert!(sent.handed_out > 100 && sent.copies_out > 1_000, "{sent:?}");
        assert_eq!(allocations, 0);
    }
}
