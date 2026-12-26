//! Entities that live for a short time cost no memory requests: once there
//! were as many shots at once as there ever are, creating, removing, showing,
//! handing over and creating them again after a late input asks for none.

use latch_core::ecs::EntityBuilder;
use latch_core::events::Event;
use latch_core::scheduler::{Schedule, Simulation, Snapshot, System, View};
use latch_core::{Game, Key, Position, Velocity};
use latch_net::authority::AuthorityMap;
use latch_net::exchange::BorderExchange;
use latch_net::in_process::{peers, PeerSide};
use latch_net::territory::Territory;
use latch_net::NodeId;
use std::alloc::{GlobalAlloc, Layout, System as Heap};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Gun {
    aim: i32,
}
latch_core::define_component!(Gun { aim }, "spawn_allocations.Gun");

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Shot {
    ticks_left: i32,
}
latch_core::define_component!(Shot { ticks_left }, "spawn_allocations.Shot");

/// Only some shots have it: they are of another archetype.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Charge {
    values: [i64; 24],
}
latch_core::define_component!(Charge { values }, "spawn_allocations.Charge");

#[derive(Clone, Copy, Debug)]
struct Gone;
impl Event for Gone {
    const KIND: &'static str = "spawn_allocations.Gone";
}

/// Too large to be kept in place: its memory is shared by all copies.
#[derive(Clone, Copy, Debug)]
struct Wreck {
    parts: [i32; 30],
}
impl Event for Wreck {
    const KIND: &'static str = "spawn_allocations.Wreck";
}

const LIFE: i32 = 12;
/// When guns shoot.
#[derive(Clone)]
struct Fire {
    /// In these ticks all of them do: never again are there as many shots.
    busiest: std::ops::Range<u64>,
    /// In other ticks from none of them to eight in so many.
    one_in: u64,
    /// The first tick counted.
    warm: u64,
}

/// Counted from before the shots of the busiest time are gone.
const LONG: Fire = Fire {
    busiest: 30..60,
    one_in: 8,
    warm: 65,
};
/// Everything of which there are two or more must be ready for the busiest
/// tick, though only one of them saw it.
const BURST: Fire = Fire {
    busiest: 40..41,
    one_in: 160,
    warm: 80,
};
/// Nobody shoots, until no shot is left.
const QUIET: std::ops::Range<u64> = 200..220;
const END: u64 = 400;

impl Fire {
    fn shoots(&self, gun: Key, tick: u64) -> bool {
        let roll = Key::derive(gun, tick, 0).0;
        let share = Key::derive(Key(0), tick, 1).0 % 9;
        self.busiest.contains(&tick) || (!QUIET.contains(&tick) && roll % self.one_in < share)
    }
}

/// Guns in a row along x, `apart` from each other.
fn armed(guns: std::ops::Range<i32>, apart: i32, fire: Fire) -> Simulation {
    let shoot = System::new("shoot")
        .reads::<Position>()
        .reads::<Gun>()
        .each(move |c| {
            let tick = c.info().tick;
            let rows = c.keys()?.iter().zip(c.read::<Position>()?);
            for ((&gun, &from), aimed) in rows.zip(c.read::<Gun>()?) {
                if !fire.shoots(gun, tick) {
                    continue;
                }
                let shot = EntityBuilder::new()
                    .with(from)
                    .with(Velocity::new(aimed.aim, 0, 0))
                    .with(Shot { ticks_left: LIFE });
                let shot = match gun.0 % 3 {
                    0 => shot.with(Charge { values: [1; 24] }),
                    _ => shot,
                };
                c.spawn(Key::derive(gun, tick, 2), shot)?;
            }
            Ok(())
        });
    let fly = System::new("fly")
        .reads::<Velocity>()
        .writes::<Position>()
        .writes::<Shot>()
        .each(|c| {
            let velocities = c.read::<Velocity>()?;
            let (positions, shots) = (c.write::<Position>()?, c.write::<Shot>()?);
            for (row, (at, shot)) in positions.iter_mut().zip(shots).enumerate() {
                at.x += velocities[row].x;
                shot.ticks_left -= 1;
                if shot.ticks_left == 0 {
                    c.emit(row, Gone)?;
                    c.emit(row, Wreck { parts: [at.x; 30] })?;
                    c.despawn(row)?;
                }
            }
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![shoot, fly]).unwrap(), 1);
    for i in guns {
        let x = i * apart;
        let gun = EntityBuilder::new()
            .with(Position { x, y: 0, z: 1_000 })
            .with(Gun {
                aim: if i % 2 == 0 { 400 } else { -400 },
            });
        sim.spawn(Key((i + 1_000_000) as u64), gun).unwrap();
    }
    sim
}

/// Allocations of one server and of the client that shows its states, on
/// all threads, and the state at the end. The game itself adds entities
/// between ticks as well.
fn alone(fire: Fire, late: bool) -> (usize, Snapshot) {
    let mut game = Game::from_simulation(armed(0..3_000, 100, fire.clone()));
    let mut view = View::new();
    let (mut before, mut shots) = (0, 0);
    for tick in 0..END {
        if tick == fire.warm {
            before = TOTAL.load(Relaxed);
        }
        let added = match tick {
            _ if fire.busiest.contains(&tick) => 50,
            _ if QUIET.contains(&tick) => 0,
            _ => tick % 50,
        };
        for i in 0..added {
            let added = EntityBuilder::new()
                .with(Position {
                    x: i as i32,
                    y: 0,
                    z: 0,
                })
                .with(Velocity::new(1, 0, 0))
                .with(Shot { ticks_left: LIFE });
            game.spawn(Key(tick * 100 + i), added).unwrap();
        }
        if late && tick > 20 && tick % 3 == 0 {
            let gun = Key(1_000_000 + tick);
            let aimed = Gun { aim: tick as i32 };
            game.input_at(tick - 3 - tick % 11, gun, aimed).unwrap();
        }
        game.step().unwrap();
        view.show(&game.publish()).unwrap();
        let now = view.state().entity_count() - 3_000;
        assert!(now == 0 || tick + 1 != QUIET.end);
        shots = shots.max(now);
    }
    let asked = TOTAL.load(Relaxed) - before;
    assert_eq!(game.rollbacks().count > 50, late);
    assert_eq!(view.state().state_hash(), game.simulation().state_hash());
    assert!(shots >= 3_000, "only {shots} shots");
    (asked, game.simulation().save())
}

/// Allocations of one of two servers; shots fly over the border.
fn beside(me: u64, link: PeerSide) -> usize {
    let guns = [-1_000..0, 0..1_000];
    let mut game = Game::from_simulation(armed(guns[me as usize].clone(), 30, LONG));
    let map = AuthorityMap::two_cells(NodeId(0), NodeId(1));
    let links = [(NodeId(1 - me), link)];
    let border = BorderExchange::new(NodeId(me), Territory::new(map, 3_000), links);
    let meter = border.traffic();
    game.join(border);
    let mut before = 0;
    for tick in 0..END {
        if tick == LONG.warm {
            before = COUNT.get();
        }
        if tick > 20 && tick % 5 == me {
            let gun = Key(1_000_003);
            let aimed = Gun { aim: tick as i32 };
            game.input_at(tick - 3 - tick % 7, gun, aimed).unwrap();
        }
        game.step().unwrap();
    }
    assert!(meter.read().handed_out > 1_000);
    COUNT.get() - before
}

fn on_threads<T: Send>(threads: usize, run: impl FnOnce() -> T + Send) -> T {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
    pool.unwrap().install(run)
}

// One test: another one running beside it would be counted too.
#[test]
fn short_lived_entities_ask_for_no_memory() {
    for (fire, late) in [(LONG, false), (LONG, true), (BURST, false), (BURST, true)] {
        let (asked, one) = on_threads(1, || alone(fire.clone(), late));
        assert_eq!(asked, 0, "one thread, late inputs: {late}");
        let (asked, four) = on_threads(4, || alone(fire, late));
        assert_eq!(asked, 0, "four threads, late inputs: {late}");
        assert!(one == four, "threads changed the state or its order");
    }
    let (a, b) = peers();
    let asked = std::thread::scope(|scope| {
        let a = scope.spawn(move || on_threads(1, || beside(0, a)));
        let b = scope.spawn(move || on_threads(1, || beside(1, b)));
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(asked, [0, 0], "two servers");
}
