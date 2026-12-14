//! cargo run --release --example intent_cost
use latch_core::{Key, Position};
use latch_services::{
    character::{flat_motor, Locomotion, Walker},
    intents::{ai, Sources},
};
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    use latch_core::scheduler::{Schedule, Simulation};
    let schedule = Schedule::build(vec![flat_motor(100., 100.)?])?;
    let mut game = latch_core::Game::from_simulation(Simulation::new(schedule, 0));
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
