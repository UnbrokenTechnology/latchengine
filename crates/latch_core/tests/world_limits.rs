//! What a game says about its world holds: no query of a longer range, no
//! wider body (issue #112). Ranges that go too far do not compile: see the
//! examples of `define_range!` and `distance!`.

use latch_core::collision::SphereBody;
use latch_core::ecs::query::{Bvh, Limits, Ray, SpatialGrid, StandardLimits, WorldLimits};
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{AccessError, Schedule, SimError, Simulation, System, TickInputs};
use latch_core::{define_range, define_world_limits, Body, Key, Position, Velocity};

define_world_limits!(Garden { look: 5 METERS, widest_body: 1 METERS });
define_world_limits!(Hills { look: 300 METERS, widest_body: 40 METERS });
define_range!(Rifle, 300 METERS in Hills);

#[derive(Clone, Copy)]
enum Ask {
    Grid,
    Tree,
    Beam,
}

fn asking(ask: Ask) -> Schedule {
    let system = System::new("ask")
        .reads::<Position>()
        .writes::<Velocity>()
        .queries::<Position, SpatialGrid>()
        .queries::<Position, Bvh>()
        .each(move |chunk| {
            let grid = chunk.query::<Position, SpatialGrid>()?;
            let bvh = chunk.query::<Position, Bvh>()?;
            for &at in chunk.read::<Position>()? {
                // However short this one is: its range is too long.
                let distance = Rifle::up_to(1);
                match ask {
                    Ask::Grid => grid.for_each_near(at, distance, |_| {}),
                    Ask::Tree => bvh.for_each_near(at, distance, |_| {}),
                    Ask::Beam => drop(bvh.first_hit(&Ray::within::<Rifle>(at, at))),
                }
            }
            Ok(())
        });
    Schedule::build(vec![system]).unwrap()
}

fn sphere(diameter: i32) -> EntityBuilder {
    EntityBuilder::new()
        .with(Position::default())
        .with(Velocity::default())
        .with(SphereBody { diameter, mass: 1 })
}

fn tick(schedule: Schedule) {
    let mut sim = Simulation::new(schedule, 0);
    sim.spawn(Key(1), sphere(2)).unwrap();
    sim.tick(&TickInputs::new()).unwrap();
}

#[test]
fn a_range_of_the_stated_world_is_answered() {
    for ask in [Ask::Grid, Ask::Tree, Ask::Beam] {
        tick(asking(ask).with_limits::<Hills>());
    }
}

#[test]
#[cfg(debug_assertions)]
fn a_range_of_another_world_panics_in_debug_builds() {
    for ask in [Ask::Grid, Ask::Tree, Ask::Beam] {
        for (schedule, look) in [
            (asking(ask), "60 m far"),
            (asking(ask).with_limits::<Garden>(), "5 m far"),
        ] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(schedule)));
            let said = *result.expect_err("refused").downcast::<String>().unwrap();
            assert!(
                said.contains("a range of 300 m") && said.contains(look),
                "{said}"
            );
        }
    }
}

fn idle() -> System {
    System::new("idle").reads::<Position>().each(|_| Ok(()))
}

#[test]
fn a_body_wider_than_stated_is_refused() {
    let schedule = Schedule::build(vec![idle()]).unwrap();
    let mut sim = Simulation::new(schedule.with_limits::<Garden>(), 0);
    assert_eq!(sim.limits(), Some(Limits::of::<Garden>()));
    sim.spawn(Key(1), sphere(100_000)).unwrap();
    let refused = sim.spawn(Key(2), sphere(100_001)).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("is 1.00001 m wide, but the widest of this game is 1 m"),
        "{refused}"
    );
    assert!(!sim.contains(Key(2)));
    // Tall is fine, wide is not.
    let capsule = |radius| {
        EntityBuilder::new()
            .with(Position::default())
            .with(Body::capsule(radius, 30.).unwrap())
    };
    sim.spawn(Key(3), capsule(0.5)).unwrap();
    assert!(sim.spawn(Key(4), capsule(0.51)).is_err());
}

#[test]
fn a_system_cannot_spawn_a_wider_one_either() {
    let spawner = System::new("spawner").reads::<Position>().each(|chunk| {
        let refused = chunk.spawn(Key(2), sphere(100_001)).unwrap_err();
        assert!(matches!(
            refused,
            AccessError::BodyTooWide { key: Key(2), .. }
        ));
        chunk.spawn(Key(3), sphere(100_000))
    });
    let schedule = Schedule::build(vec![spawner]).unwrap();
    let mut sim = Simulation::new(schedule.with_limits::<Garden>(), 0);
    sim.spawn(Key(1), sphere(1)).unwrap();
    sim.tick(&TickInputs::new()).unwrap();
    assert_eq!(sim.keys(), [Key(1), Key(3)]);
}

/// A game that never asks a view and says nothing may have any body.
#[test]
fn limits_apply_from_the_first_query_on() {
    let wide = || sphere(StandardLimits::WIDEST_BODY + 1);
    let mut free = Simulation::new(Schedule::build(vec![idle()]).unwrap(), 0);
    assert_eq!(free.limits(), None);
    free.spawn(Key(1), wide()).unwrap();

    let mut asks = Simulation::new(asking(Ask::Grid), 0);
    assert_eq!(asks.limits(), Some(Limits::of::<StandardLimits>()));
    assert!(matches!(
        asks.spawn(Key(1), wide()),
        Err(SimError::Access(AccessError::BodyTooWide { .. }))
    ));
    asks.spawn(Key(1), sphere(StandardLimits::WIDEST_BODY))
        .unwrap();
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a body is 1.00002 m wide, but the widest of this game is 1 m")]
fn a_body_that_grows_too_wide_panics_in_debug_builds() {
    let ask = System::new("ask")
        .reads::<Position>()
        .queries::<Position, Bvh>()
        .each(|_| Ok(()));
    let schedule = Schedule::build(vec![ask]).unwrap().with_limits::<Garden>();
    let mut sim = Simulation::new(schedule, 0);
    sim.spawn(Key(1), sphere(100_000)).unwrap();
    let mut inputs = TickInputs::new();
    let grown = SphereBody {
        diameter: 100_002,
        mass: 1,
    };
    inputs.set(Key(1), grown);
    sim.tick(&inputs).unwrap();
}
