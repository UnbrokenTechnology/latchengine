//! Systems that query views give the same game on any number of threads, in
//! any storage order, on two servers as on one, and after a rollback; and
//! the schedule refuses what could not (issue #33).

mod common;

use common::query_scene::*;
use latch_core::ecs::query::*;
use latch_core::ecs::PageBudget;
use latch_core::game::{movement, Axis};
use latch_core::scheduler::*;
use latch_core::{define_component, distance, Body, Game, Key, LevelBox, Position, Velocity};

/// What an entity saw this tick, folded in the order it was seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Seen {
    grid: u64,
    bvh: u64,
    ray: u64,
    orcs: u64,
}
define_component!(
    Seen {
        grid,
        bvh,
        ray,
        orcs
    },
    "query_views.Seen"
);

const REACH: i32 = 150_000;
latch_core::define_range!(Reach, 1.5 METERS);
latch_core::define_range!(Sight, 20 METERS);

fn fold(sum: &mut u64, value: u64) {
    *sum = sum.rotate_left(7).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ value;
}

fn look() -> System {
    System::new("look")
        .reads::<Position>()
        .writes::<Seen>()
        .writes::<Velocity>()
        .queries::<Position, SpatialGrid>()
        .queries::<Position, Bvh>()
        .queries::<Faction, InvertedIndex>()
        .each(|chunk| {
            let grid = chunk.query::<Position, SpatialGrid>()?;
            let bvh = chunk.query::<Position, Bvh>()?;
            let index = chunk.query::<Faction, InvertedIndex>()?;
            let rows = chunk
                .write::<Seen>()?
                .iter_mut()
                .zip(chunk.write::<Velocity>()?);
            for (((seen, v), &p), &key) in rows.zip(chunk.read::<Position>()?).zip(chunk.keys()?) {
                grid.for_each_near(p, Reach::full(), |n| fold(&mut seen.grid, n.key.0));
                bvh.for_each_near(p, Reach::full(), |n| fold(&mut seen.bvh, n.key.0));
                let ahead = Position {
                    x: p.x + 40 * v.x,
                    y: p.y,
                    z: p.z + 40 * v.z,
                };
                if let Some(hit) = bvh.first_hit_where(&Ray::within::<Sight>(p, ahead), |k| k != key) {
                    fold(&mut seen.ray, hit.key.0 ^ u64::from(hit.step));
                    // Turn away, so that what is seen changes the game.
                    if chunk.info().tick % 8 == key.0 % 8 {
                        (v.x, v.z) = (-v.z, v.x);
                    }
                }
                // Not the whole list: far entities are not on this server.
                for &orc in index.get(1000) {
                    if let Some(near) = grid.nearest(p, Reach::up_to(REACH / 4), |k| k == orc) {
                        fold(&mut seen.orcs, near.key.0);
                    }
                }
            }
            Ok(())
        })
}

fn views() -> QueryViews {
    let mut views = QueryViews::standard();
    views.register::<Position, _>(SpatialGrid::new(REACH as u32));
    views.register::<Faction, _>(InvertedIndex::default());
    views
}

fn schedule() -> Schedule {
    Schedule::build_with_views(vec![look(), movement()], views()).unwrap()
}

fn scene(seed: u64, n: usize) -> Vec<(Key, latch_core::ecs::EntityBuilder)> {
    let mut random = Random(seed);
    let mut all: Vec<_> = things(seed, n, [1_000_000, 100_000, 1_000_000])
        .iter()
        .filter(|t| t.at.x.abs() <= 1_000_000)
        .map(|t| {
            let v = Velocity::new(random.within(-4000, 4000), 0, random.within(-4000, 4000));
            (t.key, builder(t).with(v).with(Seen::default()))
        })
        .collect();
    let floor = LevelBox::meters([2., -1., 0.], [4., 1., 3.]).unwrap();
    let ramp = LevelBox::meters([-3., 0., 2.], [2., 1., 3.])
        .unwrap()
        .rotated([0., 30., 20.])
        .unwrap();
    for (key, level_box) in [(1, floor), (2, ramp)] {
        all.push((
            Key(key),
            latch_core::ecs::EntityBuilder::new().with(level_box),
        ));
    }
    all
}

fn simulation(seed: u64, n: usize, reversed: bool, page: PageBudget) -> Simulation {
    let mut sim = Simulation::with_page_budget(schedule(), seed, page);
    let mut scene = scene(seed, n);
    if reversed {
        scene.reverse();
    }
    for (key, builder) in scene {
        sim.spawn(key, builder).unwrap();
    }
    sim
}

fn hashes(sim: &mut Simulation, ticks: usize) -> Vec<u64> {
    (0..ticks)
        .map(|_| {
            sim.tick(&TickInputs::new()).unwrap();
            sim.state_hash()
        })
        .collect()
}

#[test]
fn threads_and_storage_order_change_nothing() {
    let mut all_ticks = 0u64;
    for seed in [1, 2, 3] {
        let run = |threads: usize, reversed: bool, page: PageBudget| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| hashes(&mut simulation(seed, 3_000, reversed, page), 12))
        };
        let one = run(1, false, PageBudget::detect());
        assert!(one.windows(2).all(|w| w[0] != w[1]));
        assert_eq!(one, run(8, false, PageBudget::detect()));
        assert_eq!(one, run(5, true, common::logic_game::small_pages(128)));
        for hash in one {
            all_ticks = (all_ticks ^ hash).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    // The same on every CPU: found on Windows x86-64, checked wherever this runs.
    // A deliberate change to the scene or to the order of answers changes it.
    assert_eq!(all_ticks, 0x310a_c34e_dfae_8563, "{all_ticks:#018x}");
}

/// Copies reach as far as anything looks: the longest ray, or `REACH` and
/// the biggest radius or box.
#[test]
fn two_servers_see_what_one_sees() {
    const MARGIN: i64 = 900_000;
    for seed in [4, 5] {
        let mut one = simulation(seed, 1_500, false, PageBudget::detect());
        let mut two = [
            simulation(seed, 1_500, true, PageBudget::detect()),
            Simulation::new(schedule(), seed),
        ];
        let place = |sim: &Simulation, key| sim.get::<Position>(key).map_or(0, |p| i64::from(p.x));
        let (mut handed_over, mut copied) = (0, 0);
        for tick in 0..40 {
            for from in 0..2 {
                for key in two[from].keys() {
                    if usize::from(place(&two[from], key) >= 0) != from {
                        let record = two[from].take(key).unwrap();
                        two[1 - from].insert(&record).unwrap();
                        handed_over += usize::from(tick > 0);
                    }
                }
            }
            for to in 0..2 {
                let other = &two[1 - to];
                let near = other
                    .keys()
                    .into_iter()
                    .filter(|&k| place(other, k).abs() <= MARGIN);
                let copies: Vec<_> = near.map(|k| other.record(k).unwrap()).collect();
                copied += copies.len();
                two[to].set_ghosts(&copies).unwrap();
            }
            one.tick(&TickInputs::new()).unwrap();
            two.iter_mut()
                .for_each(|s| s.tick(&TickInputs::new()).unwrap());
            let sum = two[0].state_hash().wrapping_add(two[1].state_hash());
            assert_eq!(sum, one.state_hash(), "seed {seed}, tick {tick}");
        }
        assert!(handed_over > 10 && copied > 1_000, "{handed_over} {copied}");
    }
}

#[test]
fn late_input_and_restore_give_the_game_that_had_it_on_time() {
    let game = || Game::from_simulation(simulation(6, 1_000, false, PageBudget::detect()));
    let (mut on_time, mut late, mut locked) = (game(), game(), game());
    locked.lock_axis(Axis::Y);
    let actor = on_time.simulation().keys()[500];
    let turn = Velocity::new(9_000, 0, -9_000);
    on_time.input_at(5, actor, turn).unwrap();
    for tick in 0..20 {
        if tick == 15 {
            assert_ne!(
                on_time.simulation().state_hash(),
                late.simulation().state_hash()
            );
            late.input_at(5, actor, turn).unwrap();
        }
        for game in [&mut on_time, &mut late, &mut locked] {
            game.step().unwrap();
        }
    }
    assert_eq!(late.rollbacks().ticks_rerun, 10);
    assert_eq!(
        on_time.simulation().state_hash(),
        late.simulation().state_hash()
    );

    let saved = late.simulation().save();
    let mut other = Game::from_simulation(Simulation::new(schedule(), 0));
    other.restore(&saved).unwrap();
    for game in [&mut late, &mut other] {
        game.step().unwrap();
    }
    assert_eq!(
        other.simulation().state_hash(),
        late.simulation().state_hash()
    );
}

#[test]
fn a_view_shows_the_inputs_and_the_start_of_the_tick() {
    let find = System::new("find")
        .reads::<Position>()
        .writes::<Seen>()
        .queries::<Position, SpatialGrid>()
        .run_world_with_output(|world, _, out| {
            let grid = out.query::<Position, SpatialGrid>()?;
            assert!(out.query::<Position, Bvh>().is_err());
            let at = Position { x: 700, y: 0, z: 0 };
            let found = grid.nearest(at, Reach::up_to(10), |_| true).map_or(0, |n| n.key.0);
            world.for_each(&[<Seen as latch_core::ecs::Component>::id()], |storage| {
                let column = storage
                    .column_mut(<Seen as latch_core::ecs::Component>::id())
                    .unwrap();
                for page in column
                    .pages_write_typed::<Seen>()
                    .unwrap()
                    .into_tiles(usize::MAX)
                {
                    page.rows.iter_mut().for_each(|seen| seen.grid = found);
                }
            });
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![find, movement()]).unwrap(), 0);
    let mover = latch_core::ecs::EntityBuilder::new();
    let mover = mover
        .with(Position::default())
        .with(Velocity::new(50, 0, 0))
        .with(Seen::default());
    sim.spawn(Key(9), mover).unwrap();
    sim.tick(&TickInputs::new()).unwrap();
    assert_eq!(sim.get::<Seen>(Key(9)).unwrap().grid, 0);
    let mut inputs = TickInputs::new();
    inputs.set(Key(9), Position { x: 705, y: 0, z: 0 });
    sim.tick(&inputs).unwrap();
    assert_eq!(sim.get::<Seen>(Key(9)).unwrap().grid, 9);
    // It started this tick 55 away.
    sim.tick(&TickInputs::new()).unwrap();
    assert_eq!(sim.get::<Seen>(Key(9)).unwrap().grid, 0);
}

#[test]
fn the_schedule_refuses_unsafe_queries() {
    // Moving first would show one server's new positions among the others' old ones.
    let refused = Schedule::build_with_views(vec![movement(), look()], views()).err();
    assert!(
        matches!(refused, Some(ScheduleError::LookupAfterWrite { .. })),
        "{refused:?}"
    );
    // The tree also reads the sizes.
    let grow = System::new("grow").writes::<Body>().each(|_| Ok(()));
    let shoot = System::new("shoot")
        .reads::<Position>()
        .queries::<Position, Bvh>()
        .each(|_| Ok(()));
    let refused = Schedule::build(vec![grow, shoot]).err();
    assert!(
        matches!(refused, Some(ScheduleError::LookupAfterWrite { .. })),
        "{refused:?}"
    );
    let refused = Schedule::build(vec![look()]).err();
    assert!(
        matches!(refused, Some(ScheduleError::UnknownView { .. })),
        "{refused:?}"
    );

    let sneak = System::new("sneak").reads::<Position>().each(|chunk| {
        chunk.query::<Position, SpatialGrid>()?;
        Ok(())
    });
    let mut sim = Simulation::new(Schedule::build(vec![sneak]).unwrap(), 0);
    sim.spawn(
        Key(1),
        latch_core::ecs::EntityBuilder::new().with(Position::default()),
    )
    .unwrap();
    let refused = sim.tick(&TickInputs::new()).err();
    assert!(
        matches!(
            refused,
            Some(SimError::Access(AccessError::UndeclaredQuery { .. }))
        ),
        "{refused:?}"
    );
}

/// What the engine answers without code of the game: built-in components,
/// the standard schedule views.
#[test]
fn near_and_ray_work_on_built_in_components() {
    let look = System::new("look")
        .reads::<Position>()
        .writes::<Seen>()
        .queries::<Position, SpatialGrid>()
        .queries::<Position, Bvh>()
        .each(|chunk| {
            let (grid, bvh) = (
                chunk.query::<Position, SpatialGrid>()?,
                chunk.query::<Position, Bvh>()?,
            );
            for ((seen, &p), &me) in chunk
                .write::<Seen>()?
                .iter_mut()
                .zip(chunk.read::<Position>()?)
                .zip(chunk.keys()?)
            {
                seen.grid = 0;
                grid.for_each_near(p, distance!(Sight, 3 METERS), |n| seen.grid += u64::from(n.key != me));
                let ahead = Position {
                    x: p.x + 2_000_000,
                    ..p
                };
                seen.ray = bvh
                    .first_hit_where(&Ray::within::<Sight>(p, ahead), |k| k != me)
                    .map_or(0, |h| h.key.0);
            }
            Ok(())
        });
    let schedule = Schedule::build(vec![look, latch_core::level::movement()]).unwrap();
    let mut game = Game::from_simulation(Simulation::new(schedule, 0));
    let man = |x: f64| {
        let body = Body::capsule(0.32, 1.8).unwrap();
        let at = Position::meters(x, 0.9, 0.).unwrap();
        latch_core::ecs::EntityBuilder::new()
            .with(at)
            .with(Velocity::default())
            .with(body)
            .with(Seen::default())
    };
    let boxed = |x, y, size| {
        latch_core::ecs::EntityBuilder::new().with(LevelBox::meters([x, y, 0.], size).unwrap())
    };
    game.spawn(Key(1), man(0.)).unwrap();
    game.spawn(Key(2), man(2.)).unwrap();
    game.spawn(Key(3), man(8.)).unwrap();
    game.spawn(Key(10), boxed(0., -0.5, [40., 1., 40.]))
        .unwrap();
    game.spawn(Key(11), boxed(5., 1., [0.2, 2., 4.])).unwrap();
    game.step().unwrap();
    let seen = [1, 2, 3].map(|k| game.get::<Seen>(Key(k)).unwrap());
    assert_eq!(seen.map(|s| s.grid), [1, 1, 0]);
    assert_eq!(seen.map(|s| s.ray), [2, 11, 0]);
}
