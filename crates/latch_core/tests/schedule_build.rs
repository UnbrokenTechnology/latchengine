//! How a schedule is grouped into stages, and what it refuses to build.

mod common;

use common::logic_game::*;
use latch_core::ecs::PageBudget;
use latch_core::scheduler::{Key, Schedule, ScheduleError, SimError, System, TickInputs};

#[test]
fn independent_systems_share_a_stage() {
    let schedule = schedule();
    assert_eq!(
        schedule.stages(),
        vec![
            vec!["tether", "link_force", "fire", "age", "regen"],
            vec!["steer"],
            vec!["move"]
        ]
    );
}

fn noop(
) -> impl Fn(&latch_core::scheduler::Chunk<'_>) -> Result<(), latch_core::scheduler::AccessError>
       + Send
       + Sync
       + 'static {
    |_| Ok(())
}

#[test]
fn a_reader_after_a_writer_goes_to_a_later_stage_and_a_writer_after_a_reader_does_not() {
    let s = Schedule::build(vec![
        System::new("read_pos")
            .reads::<Pos>()
            .writes::<Health>()
            .each(noop()),
        System::new("write_pos")
            .reads::<Vel>()
            .writes::<Pos>()
            .each(noop()),
        System::new("read_pos_again")
            .reads::<Pos>()
            .writes::<Bullet>()
            .each(noop()),
        System::new("write_pos_again").writes::<Pos>().each(noop()),
    ])
    .unwrap();
    assert_eq!(
        s.stages(),
        vec![
            vec!["read_pos", "write_pos"],
            vec!["read_pos_again", "write_pos_again"]
        ]
    );
}

#[test]
fn lookup_of_a_component_written_earlier_in_the_tick_is_refused() {
    let err = Schedule::build(vec![
        System::new("move")
            .reads::<Vel>()
            .writes::<Pos>()
            .each(noop()),
        System::new("follow")
            .writes::<Vel>()
            .looks_up::<Pos>()
            .each(noop()),
    ]);
    match err {
        Err(ScheduleError::LookupAfterWrite { system, writer, .. }) => {
            assert_eq!((system.as_str(), writer.as_str()), ("follow", "move"));
        }
        other => panic!("expected LookupAfterWrite, got {:?}", other.err()),
    }
    // The other order is fine: `follow` reads the previous tick's positions.
    Schedule::build(vec![
        System::new("follow")
            .writes::<Vel>()
            .looks_up::<Pos>()
            .each(noop()),
        System::new("move")
            .reads::<Vel>()
            .writes::<Pos>()
            .each(noop()),
    ])
    .unwrap();
}

#[test]
fn bad_declarations_are_refused() {
    let cases: Vec<(Vec<System>, &str)> = vec![
        (
            vec![
                System::new("a").writes::<Pos>().each(noop()),
                System::new("a").writes::<Vel>().each(noop()),
            ],
            "DuplicateName",
        ),
        (vec![System::new("a").writes::<Pos>()], "NoCode"),
        (
            vec![System::new("a").looks_up::<Pos>().each(noop())],
            "EmptyAccess",
        ),
        (
            vec![System::new("a").writes::<Key>().each(noop())],
            "WritesKey",
        ),
    ];
    for (systems, expected) in cases {
        let err = Schedule::build(systems).err().map(|e| format!("{e:?}"));
        assert!(
            err.as_deref().is_some_and(|e| e.starts_with(expected)),
            "expected {expected}, got {err:?}"
        );
    }
}

#[test]
fn undeclared_access_fails_the_tick() {
    let mut sim = latch_core::scheduler::Simulation::with_page_budget(
        Schedule::build(vec![sneaky()]).unwrap(),
        0,
        PageBudget::detect(),
    );
    sim.spawn(
        Key(1),
        latch_core::ecs::EntityBuilder::new()
            .with(Pos { x: 0, y: 0 })
            .with(Vel { x: 0, y: 0 }),
    )
    .unwrap();
    match sim.tick(&TickInputs::new()) {
        Err(SimError::Access(e)) => assert!(e.to_string().contains("sneaky")),
        other => panic!("expected an access error, got {other:?}"),
    }
}

#[test]
fn inputs_reach_only_owned_entities() {
    let mut sim = build(scene(10, 0), PageBudget::detect(), 0);
    let mut inputs = TickInputs::new();
    inputs.set(walker_key(3), Thrust { x: 5, y: -5 });
    inputs.set(Key(424_242), Thrust { x: 1, y: 1 }); // owned elsewhere: ignored
    sim.tick(&inputs).unwrap();
    assert_eq!(
        sim.get::<Thrust>(walker_key(3)),
        Some(Thrust { x: 5, y: -5 })
    );
}
