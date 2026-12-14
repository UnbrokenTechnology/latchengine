//! Walk Sky Orchard or verify the recorded route.
use anyhow::{ensure, Result};
mod orchard;
use latch_runtime::Position;
use orchard::{recorded, TICKS};

fn headless() -> Result<Vec<u64>> {
    let (mut replay, player) = recorded()?;
    let game = &mut replay.game;
    let mut hashes = Vec::with_capacity(TICKS);
    for _ in 0..TICKS {
        replay.sources.step(game)?;
        hashes.push(game.simulation().state_hash());
        if game.next_tick() % 100 == 0 {
            println!(
                "tick {} player {:?}",
                game.next_tick(),
                game.get::<Position>(player).unwrap()
            );
        }
    }
    println!("{:?} simulated, {:?}", game.simulated_time(), game.timing());
    Ok(hashes)
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => orchard::playable()?.0.run(),
        Some("--headless") => headless().map(|_| ()),
        Some("--verify") => {
            let reference = headless()?;
            let actual = match std::env::args().nth(2) {
                Some(hz) => recorded()?.0.replay_windowed_at(TICKS, hz.parse()?)?,
                None => recorded()?.0.replay_windowed(TICKS)?,
            };
            for (tick, (expected, got)) in reference.iter().zip(&actual).enumerate() {
                ensure!(expected == got, "window diverged at tick {tick}");
            }
            println!("Matched {TICKS} headless and windowed tick hashes.");
            Ok(())
        }
        _ => anyhow::bail!("usage: latch [--headless | --verify [hz]]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_recording_survives_catch_up() -> Result<()> {
        let reference = headless()?;
        let player = latch_runtime::Key(1);
        // Keep the original host recording independent of the metric constructors.
        use latch_runtime::{Game, Velocity};
        let mut original = Game::new();
        original.spawn_mover(player, Velocity::new(4000, 0, 0))?;
        for (tick, x) in [
            (100, -4000),
            (300, 4000),
            (500, -4000),
            (700, 4000),
            (900, -4000),
        ] {
            original
                .inputs_at(tick)?
                .set(player, Velocity::new(x, 0, 0));
        }
        let mut metric = Game::new();
        metric.spawn_mover(player, Velocity::metres_per_second(2.5, 0., 0.)?)?;
        for tick in 0..TICKS {
            if tick % 200 == 100 {
                metric.input(
                    player,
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
        let (mut view, player) = recorded()?;
        let mut observed = Vec::new();
        for _ in 0..250 {
            view.advance(std::time::Duration::from_millis(64), |_, state| {
                observed.push(state.state_hash());
            })?;
        }
        assert_eq!(observed, reference);
        let game = view.game;
        assert_eq!(game.simulated_time(), std::time::Duration::from_secs(16));
        assert_eq!(game.get::<Position>(player), Some(Position::default()));
        Ok(())
    }
}
