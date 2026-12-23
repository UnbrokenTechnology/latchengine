use latch_core::{
    time::{TICK_DURATION, TICK_RATE_HZ},
    Game, Key, Position, Velocity,
};
use std::time::Duration;

const PLAYER: Key = Key(1);

#[test]
fn one_long_frame_keeps_distinct_commands_debt_and_fraction() {
    let mut game = Game::new();
    game.spawn_mover(PLAYER, Velocity::default()).unwrap();
    game.input(PLAYER, Velocity::new(1, 0, 0));
    for id in 1..10 {
        game.inputs_at(id)
            .unwrap()
            .set(PLAYER, Velocity::new(1 << id, 0, 0));
    }
    let mut trace = Vec::new();
    for (ms, steps, debt, alpha) in [
        (8, 0, 0, 0.5),
        (160, 4, 6, 1.0),
        (0, 4, 2, 1.0),
        (0, 2, 0, 0.5),
    ] {
        let ran = game
            .advance_with(Duration::from_millis(ms), |tick, sim| {
                assert_eq!(sim.tick_number(), tick + 1);
                trace.push((tick, sim.get::<Position>(PLAYER).unwrap().x));
            })
            .unwrap();
        assert_eq!(ran, steps);
        assert_eq!(game.timing().debt_ticks, debt);
        assert_eq!(game.interpolation_alpha(), alpha);
    }
    assert_eq!(
        trace,
        (0..10).map(|i| (i, (2 << i) - 1)).collect::<Vec<_>>()
    );
    assert_eq!(game.simulated_time(), Duration::from_millis(160));
    // A tick that ran is still open while it is one of the last 16
    // (tests/rollback.rs): the game will run again from it.
    assert!(game.inputs_at(9).is_ok());
    assert_eq!(game.pending_rerun(), Some(9));
}

fn recording(game: &mut Game) {
    for (tick, x) in [(0, 7), (2, -5), (3, 4), (333, 12), (877, -9)] {
        if tick >= game.next_tick() {
            game.inputs_at(tick)
                .unwrap()
                .set(PLAYER, Velocity::new(x, 1, 0));
        }
    }
}

fn replay(workers: usize, frames: bool) -> Vec<u64> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .unwrap()
        .install(|| {
            let mut game = Game::new();
            // Enough matching rows to exercise the parallel scheduler.
            for id in 1..=5000 {
                game.spawn_mover(Key(id), Velocity::new(id as i32, 1, -1))
                    .unwrap();
            }
            recording(&mut game);
            let mut hashes = Vec::new();
            let mut snapshot = None;
            for _ in 0..100 {
                if game.next_tick() == 250 {
                    snapshot = Some(game.simulation().save());
                }
                if frames {
                    for ms in [3, 12, 113, 32, 0] {
                        game.advance_with(Duration::from_millis(ms), |id, sim| {
                            assert_eq!(id as usize, hashes.len());
                            hashes.push(sim.state_hash());
                        })
                        .unwrap();
                    }
                } else {
                    for _ in 0..10 {
                        game.step().unwrap();
                        hashes.push(game.simulation().state_hash());
                    }
                }
            }
            assert_eq!(hashes.len(), 1000);
            assert_eq!(game.simulated_time(), Duration::from_secs(16));
            let stats = game.timing();
            assert_eq!(stats.samples, 256);
            assert_eq!(stats.debt_ticks, 0);
            assert!(
                stats.median <= stats.p95 && stats.p95 <= stats.p99 && stats.p99 <= stats.worst
            );

            game.advance(Duration::from_secs(1)).unwrap();
            game.restore(&snapshot.unwrap()).unwrap();
            assert_eq!(game.next_tick(), 250);
            assert_eq!(game.timing().samples, 0);
            assert_eq!(game.advance(Duration::ZERO).unwrap(), 0);
            recording(&mut game);
            for expected in &hashes[250..] {
                game.step().unwrap();
                assert_eq!(game.simulation().state_hash(), *expected);
            }
            hashes
        })
}

#[test]
fn identical_ticks_across_frames_workers_and_restore() {
    assert_eq!(TICK_DURATION, Duration::from_millis(16));
    assert_eq!(TICK_RATE_HZ, 62.5);
    let expected = replay(1, false);
    assert_eq!(expected, replay(4, true));
}

#[test]
fn restore_discards_uncommitted_commands() {
    let mut game = Game::new();
    game.spawn_mover(PLAYER, Velocity::default()).unwrap();
    let saved = game.simulation().save();
    game.input(PLAYER, Velocity::new(9, 0, 0));
    game.restore(&saved).unwrap();
    game.step().unwrap();
    assert_eq!(game.get::<Position>(PLAYER), Some(Position::default()));
}

#[test]
fn laptop_sleep_pauses_wall_time_without_losing_commands() {
    let mut game = Game::new();
    game.spawn_mover(PLAYER, Velocity::default()).unwrap();
    for tick in 0..14 {
        game.inputs_at(tick)
            .unwrap()
            .set(PLAYER, Velocity::new(tick as i32, 0, 0));
    }
    let mut ids = Vec::new();
    for ms in [600_000, 0, 0, 32] {
        game.advance_with(Duration::from_millis(ms), |id, sim| {
            assert_eq!(sim.get::<Velocity>(PLAYER).unwrap().x, id as i32);
            ids.push(id);
        })
        .unwrap();
        assert!(game.timing().debt_ticks <= 8);
    }
    assert_eq!(ids, (0..14).collect::<Vec<_>>());
    assert_eq!(game.timing().paused, Duration::from_millis(600_000 - 192));
    assert_eq!(game.simulated_time(), Duration::from_millis(224));
}

#[test]
fn sustained_overload_never_accumulates_unlimited_debt() {
    let mut game = Game::new();
    for _ in 0..1000 {
        assert_eq!(game.advance(Duration::from_millis(65)).unwrap(), 4);
        assert!(game.timing().debt_ticks <= 8);
    }
    assert_eq!(game.timing().paused, Duration::from_millis(872));
    assert_eq!(game.next_tick(), 4000);
    assert_eq!(game.advance(Duration::MAX).unwrap(), 4);
    assert_eq!(game.timing().paused, Duration::MAX);
}
