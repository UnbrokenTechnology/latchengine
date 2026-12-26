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
        metric.spawn_mover(player, Velocity::meters_per_second(2.5, 0., 0.)?)?;
        for tick in 0..TICKS {
            if tick % 200 == 100 {
                metric.input(
                    player,
                    Velocity::meters_per_second(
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
        assert_eq!(game.simulation().score(player), 3);
        assert_eq!(game.simulated_time(), std::time::Duration::from_secs(16));
        assert_eq!(game.get::<Position>(player), Some(Position::default()));
        Ok(())
    }
}

#[test]
fn course_uses_grace_and_buffer_at_every_display_rate() -> Result<()> {
    use latch_core::{character::JumpState, Key, Velocity};
    use std::time::Duration;
    let expected = headless()?;
    for hz in [30, 60, 144] {
        let (mut client, k) = recorded()?;
        let mut previous = Duration::ZERO;
        let mut hashes = vec![];
        for frame in 1..=16 * hz {
            let now = Duration::from_secs_f64(frame as f64 / hz as f64);
            client.advance(now - previous, |tick, s| {
                hashes.push(s.state_hash());
                let v = s.get::<Velocity>(k).unwrap();
                let jump = s.get::<JumpState>(k).unwrap();
                match tick {
                    50 => assert!(s.get::<Position>(Key(2)).unwrap().y > 0),
                    115 => {
                        assert!(v.y < 0);
                        assert!(jump.grace_left > 0);
                    }
                    116 | 167 => {
                        assert!(v.y > 0);
                        assert_eq!(jump.buffer_left, 0);
                        assert_eq!(jump.grace_left, 0);
                    }
                    161 => {
                        assert!(v.y < 0);
                        assert!(jump.buffer_left > 0);
                    }
                    166 => assert!(s.get::<latch_core::Body>(k).unwrap().ground().is_some()),
                    318 | 550 => {
                        assert!(s.get::<latch_core::Body>(k).unwrap().is_supported());
                        assert_eq!(v.x, if tick == 318 { 9600 } else { -2418 });
                        assert_eq!(v.y, 0);
                    }
                    420 => assert_eq!(s.get::<Position>(k).unwrap().y, 175000),
                    _ => {}
                }
            })?;
            previous = now;
        }
        assert_eq!(hashes, expected, "{hz} Hz");
    }
    Ok(())
}
