//! Walk Sky Orchard or verify the recorded route.
use anyhow::{ensure, Result};
mod first_room;
use first_room::{room, PLAYER, TICKS};
use latch_runtime::Position;

fn headless() -> Result<Vec<u64>> {
    let mut game = room()?.game;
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
        None => first_room::playable()?.run(),
        Some("--headless") => headless().map(|_| ()),
        Some("--verify") => {
            let reference = headless()?;
            let actual = room()?.replay_windowed(TICKS)?;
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
        // Keep the original host recording independent of the metric constructors.
        use latch_runtime::{Game, Velocity};
        let mut original = Game::new();
        original.spawn_mover(PLAYER, Velocity::new(4000, 0, 0))?;
        for (tick, x) in [
            (100, -4000),
            (300, 4000),
            (500, -4000),
            (700, 4000),
            (900, -4000),
        ] {
            original
                .inputs_at(tick)?
                .set(PLAYER, Velocity::new(x, 0, 0));
        }
        let mut metric = Game::new();
        metric.spawn_mover(PLAYER, Velocity::metres_per_second(2.5, 0., 0.)?)?;
        for tick in 0..TICKS {
            if tick % 200 == 100 {
                metric.input(
                    PLAYER,
                    Velocity::metres_per_second(
                        if tick % 400 == 100 { -2.5 } else { 2.5 },
                        0.,
                        0.,
                    )?,
                );
            }
            metric.step()?;
            original.step()?;
            assert_eq!(
                original.simulation().state_hash(),
                metric.simulation().state_hash()
            );
        }
        let mut view = room()?;
        let mut observed = Vec::new();
        for _ in 0..250 {
            view.advance(std::time::Duration::from_millis(64), |_, state| {
                observed.push(state.state_hash());
            })?;
        }
        assert_eq!(observed, reference);
        let game = view.game;
        assert_eq!(game.simulated_time(), std::time::Duration::from_secs(16));
        assert_eq!(game.get::<Position>(PLAYER), Some(Position::default()));
        Ok(())
    }
}
