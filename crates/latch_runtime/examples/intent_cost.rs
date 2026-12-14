//! cargo run --release --example intent_cost
use latch_core::{Key, Position};
use latch_services::{
    character::{walking_game, Locomotion, Walker},
    intents::{ai, Sources},
};
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    let mut game = walking_game(100., 100.)?;
    let mut sources = Sources::default();
    for i in 0..10000 {
        let actor = Key(i);
        game.spawn(actor, Walker::default().at(Position::default()))?;
        sources.possess(
            actor,
            ai(|actor, state| {
                let p = state.get::<Position>(actor).unwrap();
                Locomotion::walking(if p.x > 0 { -127 } else { 127 }, 0)
            }),
        );
    }
    let mut times = Vec::with_capacity(300);
    for t in 0..360 {
        let start = Instant::now();
        sources.step(&mut game)?;
        if t >= 60 {
            times.push(start.elapsed());
        }
    }
    times.sort();
    println!(
        "median {:?} p95 {:?} p99 {:?} max {:?}",
        times[149], times[284], times[296], times[299]
    );
    for i in 0..10000 {
        assert_eq!(game.get::<Position>(Key(i)), Some(Position::default()));
    }
    Ok(())
}
