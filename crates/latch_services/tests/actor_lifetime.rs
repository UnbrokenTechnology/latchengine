//! Drive the same public tick boundaries as the client and a headless game.
use latch_core::{
    scheduler::{Schedule, Simulation, System},
    Game, Key, Position,
};
use latch_services::{
    character::{flat_motor, Locomotion, Walker},
    intents::{ai, Source, Sources},
};
use std::{sync::Arc, time::Duration};

const ENEMY: Key = Key(7);
fn actor() -> latch_core::ecs::EntityBuilder {
    Walker::default().at(Position::default())
}
fn chase() -> impl Source<Locomotion> {
    ai(|key, state| {
        let p = state.get::<Position>(key).unwrap();
        Locomotion::walking(if p.x == 0 { 127 } else { -127 }, 0)
    })
}
fn world(kill: impl Fn(u64) -> bool + Send + Sync + 'static, replace: bool) -> Simulation {
    let death = System::new("death").reads::<Position>().each(move |rows| {
        if kill(rows.info().tick) {
            for (row, &key) in rows.keys()?.iter().enumerate() {
                rows.despawn(row)?;
                if replace {
                    rows.spawn(key, actor())?;
                }
            }
        }
        Ok(())
    });
    Simulation::new(
        Schedule::build(vec![flat_motor(20., 20.).unwrap(), death]).unwrap(),
        0,
    )
}

#[test]
fn death_during_catch_up_drops_ai_and_all_future_work() {
    let mut game = Game::from_simulation(world(|tick| tick == 0, false));
    game.spawn(ENEMY, actor()).unwrap();
    let mut sources = Sources::default();
    sources.possess(ENEMY, chase());
    let tape = sources.record::<Locomotion>(ENEMY);
    let marker = Arc::new(());
    let weak = Arc::downgrade(&marker);
    sources.possess_at(
        200,
        ENEMY,
        ai(move |_, _| {
            let _ = &marker;
            Locomotion::walking(0, 127)
        }),
    );
    sources
        .advance(&mut game, Duration::from_millis(64), || {}, |_, _| {})
        .unwrap();
    assert_eq!(game.next_tick(), 4);
    assert_eq!(sources.slot_count(), 0);
    // The death of tick 0 can be undone by an intent that comes late, so
    // the brain is kept until 16 ticks have followed it.
    assert!(weak.upgrade().is_some());
    assert_eq!(tape.get(0), Some(Locomotion::walking(127, 0)));
    game.spawn(ENEMY, actor()).unwrap();
    sources.step(&mut game).unwrap();
    assert_eq!(game.get::<Locomotion>(ENEMY), Some(Locomotion::default()));
    assert_eq!(tape.get(4), None);
    while game.next_tick() <= 16 {
        assert!(weak.upgrade().is_some());
        sources.step(&mut game).unwrap();
    }
    assert!(weak.upgrade().is_none());
}

#[test]
fn same_tick_key_reuse_does_not_inherit_a_brain_or_recorder() {
    let mut game = Game::from_simulation(world(|tick| tick == 0, true));
    game.spawn(ENEMY, actor()).unwrap();
    let mut sources = Sources::default();
    let tape = sources.record::<Locomotion>(ENEMY);
    sources.possess(ENEMY, chase());
    sources.possess_at(1, ENEMY, chase());
    sources.step(&mut game).unwrap();
    assert!(game.simulation().contains(ENEMY));
    assert_eq!(sources.slot_count(), 0);
    sources.step(&mut game).unwrap();
    assert_eq!(game.get::<Position>(ENEMY), Some(Position::default()));
    assert_eq!(tape.get(1), None);
}

#[test]
fn ten_thousand_short_lived_actors_leave_no_slots() {
    let mut game = Game::from_simulation(world(|_| true, false));
    let mut sources = Sources::default();
    for batch in 0..100 {
        for i in 0..100 {
            let key = Key(batch * 100 + i);
            game.spawn(key, actor()).unwrap();
            sources.possess(key, chase());
            sources.record::<Locomotion>(key);
            sources.possess_at(10_000, key, chase());
        }
        assert_eq!(sources.slot_count(), 100);
        sources.step(&mut game).unwrap();
        assert_eq!(sources.slot_count(), 0);
    }
}

#[test]
fn a_checkpoint_restores_the_ai_and_scheduled_change_across_death() {
    let mut game = Game::from_simulation(world(|tick| tick == 4, false));
    game.spawn(ENEMY, actor()).unwrap();
    let mut sources = Sources::default();
    let marker = Arc::new(());
    let weak = Arc::downgrade(&marker);
    sources.possess(
        ENEMY,
        ai(move |key, state| {
            let _ = &marker;
            chase().intent(key, state)
        }),
    );
    sources.possess_at(3, ENEMY, ai(|_, _| Locomotion::walking(0, 127)));
    sources.step(&mut game).unwrap();
    let save = sources.save(&game);
    let run = |sources: &mut Sources, game: &mut Game| {
        let mut hashes = vec![];
        for _ in 0..6 {
            sources.step(game).unwrap();
            hashes.push(game.simulation().state_hash());
        }
        assert_eq!(sources.slot_count(), 0);
        hashes
    };
    let expected = run(&mut sources, &mut game);
    assert!(weak.upgrade().is_some());
    sources.restore(&mut game, &save).unwrap();
    assert_eq!(run(&mut sources, &mut game), expected);
    drop(save);
    // The restore began a new window at tick 1; the first brain was
    // replaced at tick 3, and leaves with the last state that had it.
    while game.next_tick() <= 19 {
        assert!(weak.upgrade().is_some());
        sources.step(&mut game).unwrap();
    }
    assert!(weak.upgrade().is_none());
}

#[test]
fn pre_spawn_reservations_wait_for_ownership_and_can_be_cancelled() {
    let mut owner = world(|_| false, false);
    owner.spawn(ENEMY, actor()).unwrap();
    let mut sim = world(|_| false, false);
    sim.set_ghosts(&[owner.record(ENEMY).unwrap()]).unwrap();
    let mut game = Game::from_simulation(sim);
    let mut sources = Sources::default();
    sources.possess(ENEMY, chase());
    sources.possess(Key(8), chase());
    sources.possess_at(1, Key(9), chase());
    sources.possess_at(50, Key(10), chase());
    sources.forget(Key(10));
    for _ in 0..3 {
        sources.step(&mut game).unwrap();
    }
    assert_eq!(sources.slot_count(), 3);
    for key in [Key(8), Key(9), Key(10)] {
        game.spawn(key, actor()).unwrap();
    }
    sources.step(&mut game).unwrap();
    for key in [Key(8), Key(9)] {
        assert_eq!(
            game.get::<Locomotion>(key),
            Some(Locomotion::walking(127, 0))
        );
    }
    assert_eq!(game.get::<Locomotion>(Key(10)), Some(Locomotion::default()));
}

#[test]
fn edits_for_an_unobserved_replacement_do_not_revive_its_predecessor() {
    let mut game = Game::from_simulation(world(|tick| tick == 1, true));
    let mut sources = Sources::default();
    game.spawn(ENEMY, actor()).unwrap();
    sources.possess(ENEMY, chase());
    sources.possess_at(3, ENEMY, chase());
    let old = sources.record::<Locomotion>(ENEMY);
    sources.step(&mut game).unwrap();
    game.step().unwrap(); // replacement while the router isn't sampling
    let forward = Locomotion::walking(0, -127);
    let right = Locomotion::walking(127, 0);
    sources.possess(ENEMY, ai(move |_, _| forward));
    sources.possess_at(4, ENEMY, ai(move |_, _| right));
    let new = sources.record::<Locomotion>(ENEMY);
    for _ in 0..3 {
        sources.step(&mut game).unwrap();
    }
    assert_eq!(old.get(2), None);
    assert_eq!(new.get(2), Some(forward));
    assert_eq!(new.get(3), Some(forward));
    assert_eq!(new.get(4), Some(right));
}

#[test]
fn restored_keys_rebind_even_when_two_hosts_have_equal_restore_counts() {
    let mut sim = world(|_| false, false);
    sim.spawn(ENEMY, actor()).unwrap();
    let mut first = Game::from_simulation(world(|_| false, false));
    first.restore(&sim.save()).unwrap();
    let mut sources = Sources::default();
    sources.possess(ENEMY, chase());
    sources.step(&mut first).unwrap();

    let mut donor = world(|_| false, false);
    donor.spawn(Key(2), actor()).unwrap();
    donor.spawn(ENEMY, actor()).unwrap();
    let mut second = Game::from_simulation(world(|_| false, false));
    second.restore(&donor.save()).unwrap();
    assert_eq!(
        first.simulation().restore_count(),
        second.simulation().restore_count()
    );
    assert_ne!(
        first.simulation().local_entity(ENEMY),
        second.simulation().local_entity(ENEMY)
    );
    assert_eq!(donor.state_hash(), second.simulation().state_hash());
    sources.step(&mut second).unwrap();
    assert_eq!(second.get::<Position>(ENEMY).unwrap().x, 4000);
}

#[test]
fn despawn_spawn_and_handoff_after_load_are_new_owners() {
    let mut first = Game::from_simulation(world(|_| false, false));
    let mut sources = Sources::default();
    for key in [Key(1), Key(2), Key(3)] {
        first.spawn(key, actor()).unwrap();
        sources.possess(key, chase());
    }
    sources.step(&mut first).unwrap();
    let mut sim = world(|_| false, false);
    sim.restore(&first.simulation().save()).unwrap();
    sim.despawn(Key(1)).unwrap();
    sim.spawn(Key(1), actor()).unwrap();
    let record = sim.take(Key(2)).unwrap();
    sim.insert(&record).unwrap();
    sim.despawn(Key(3)).unwrap();
    let mut second = Game::from_simulation(sim);
    sources.step(&mut second).unwrap();
    assert_eq!(sources.slot_count(), 0);
    assert_eq!(second.get::<Position>(Key(1)), Some(Position::default()));
    second.spawn(Key(3), actor()).unwrap();
    sources.step(&mut second).unwrap();
    assert_eq!(second.get::<Position>(Key(3)), Some(Position::default()));
}
