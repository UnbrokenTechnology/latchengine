//! One input recording, played through the desktop preview or without a display.
use anyhow::{ensure, Result};
use latch_runtime::{Game, Key, Position, Velocity};

const PLAYER: Key = Key(1);
const TICKS: usize = 1000;

fn room() -> Result<Game> {
    let mut game = Game::new();
    game.spawn_mover(PLAYER, Velocity::new(4_000, 0, 0))?;
    for (tick, x) in [
        (100, -4_000),
        (300, 4_000),
        (500, -4_000),
        (700, 4_000),
        (900, -4_000),
    ] {
        game.inputs_at(tick)?.set(PLAYER, Velocity::new(x, 0, 0));
    }
    Ok(game)
}

fn headless() -> Result<Vec<u64>> {
    let mut game = room()?;
    let mut hashes = Vec::with_capacity(TICKS);
    for _ in 0..TICKS {
        game.step()?;
        hashes.push(game.simulation().state_hash());
        if game.next_tick() % 100 == 0 {
            println!(
                "tick {} player {:?}",
                game.next_tick(),
                game.get::<Position>(PLAYER).unwrap()
            );
        }
    }
    println!("{:?} simulated, {:?}", game.simulated_time(), game.timing());
    Ok(hashes)
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => latch_runtime::run(room()?, PLAYER),
        Some("--headless") => headless().map(|_| ()),
        Some("--verify") => {
            let reference = headless()?;
            let actual = latch_runtime::replay_windowed(room()?, PLAYER, TICKS)?;
            for (tick, (expected, got)) in reference.iter().zip(&actual).enumerate() {
                ensure!(expected == got, "window diverged at tick {tick}");
            }
            println!("Matched {TICKS} headless and windowed tick hashes.");
            Ok(())
        }
        _ => anyhow::bail!("usage: latch [--headless | --verify]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_recording_survives_catch_up() -> Result<()> {
        let reference = headless()?;
        let mut game = room()?;
        let mut observed = Vec::new();
        for _ in 0..250 {
            game.advance_with(std::time::Duration::from_millis(64), |_, state| {
                observed.push(state.state_hash());
            })?;
        }
        assert_eq!(observed, reference);
        assert_eq!(game.simulated_time(), std::time::Duration::from_secs(16));
        assert_eq!(game.get::<Position>(PLAYER), Some(Position::default()));
        Ok(())
    }
}
