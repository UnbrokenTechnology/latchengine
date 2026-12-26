//! cargo run --release --example pickup_cost
//! Keep every pickup in play through the timed ticks, then collect one per actor.
use latch_core::ecs::EntityBuilder;
use latch_runtime::{Game, Key, Pickup, Position, Result, Score};
use std::time::Instant;

fn point(index: u64) -> Result<Position> {
    Ok(Position::meters(
        2. * (index % 100) as f64,
        1.,
        2. * (index / 100) as f64,
    )?)
}
fn measure(players: u64) -> Result<()> {
    let mut game = Game::new();
    for index in 0..10_000 {
        game.spawn(Key(10000 + index), Pickup { points: 1 }.at(point(index)?))?;
    }
    for index in 0..players {
        let mut between = point(index * 10000 / players)?;
        between.x += latch_core::units::UNITS_PER_METER;
        game.spawn(
            Key(index),
            EntityBuilder::new().with(between).with(Score::default()),
        )?;
    }
    let mut samples = Vec::with_capacity(300);
    for tick in 0..360 {
        let start = Instant::now();
        game.step()?;
        if tick >= 60 {
            samples.push(start.elapsed().as_secs_f64() * 1000.);
        }
        assert!(game.simulation().events().is_empty());
    }
    samples.sort_by(f64::total_cmp);
    for index in 0..players {
        game.input(Key(index), point(index * 10000 / players)?);
    }
    let start = Instant::now();
    game.step()?;
    let collecting = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(game.simulation().events().len(), players as usize);
    assert_eq!(game.simulation().entity_count(), 10000);
    for index in 0..players {
        assert_eq!(game.simulation().score(Key(index)), 1);
    }
    println!("{players} collectors, ms median {:.4} p99 {:.4} worst {:.4} simultaneous collection {collecting:.4}",samples[149],samples[296],samples[299]);
    Ok(())
}
fn main() -> Result<()> {
    measure(4)?;
    measure(1000)
}
