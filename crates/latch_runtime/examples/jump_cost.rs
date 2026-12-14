//! Compare a direct velocity rule with the controller on identical level sweeps.
//! cargo run --release --example jump_cost [-- baseline]
use latch_core::{
    scheduler::{Schedule, Simulation, System},
    Body, Game, Key, LevelBox, Position, Velocity,
};
use latch_services::{
    character::{Jump, Locomotion, Walker},
    intents::{ai, Sources},
};
use std::time::Instant;

fn baseline() -> anyhow::Result<Game> {
    // The pre-controller API. Stagger takeoffs and use the same gravity,
    // speed and launch velocity as the standard settings.
    let direct = System::new("direct")
        .reads::<Locomotion>()
        .reads::<Body>()
        .writes::<Velocity>()
        .each(|rows| {
            let goals = rows.read::<Locomotion>()?;
            let bodies = rows.read::<Body>()?;
            for (i, v) in rows.write::<Velocity>()?.iter_mut().enumerate() {
                v.x = i32::from(goals[i].move_x) * 6400 / 127;
                if goals[i].jump.requests_takeoff() && bodies[i].ground().is_some() {
                    v.y = 462 * 26;
                }
            }
            Ok(())
        });
    Ok(Game::from_simulation(Simulation::new(
        Schedule::build(vec![direct, latch_core::level::movement()])?,
        0,
    )))
}
fn main() -> anyhow::Result<()> {
    let direct = std::env::args().nth(1).as_deref() == Some("baseline");
    let mut game = if direct { baseline()? } else { Game::new() };
    game.spawn_box(
        Key(10000),
        LevelBox::metres([0., -0.1, 0.], [140., 0.2, 140.])?,
    )?;
    let mut sources = Sources::default();
    let body = Body::capsule(0.32, 1.8)?.with_gravity(-18.046875)?;
    for i in 0..10000 {
        let k = Key(i);
        let p = Position::metres((i % 100) as f64 - 50., 0.9, (i / 100) as f64 - 50.)?;
        if direct {
            game.spawn(
                k,
                Walker::default().at(p).with(Velocity::default()).with(body),
            )?;
        } else {
            game.spawn_character(k, p)?;
        }
        sources.possess(
            k,
            ai(|k, state| {
                let t = state.tick_number() + k.0;
                let mut goal = Locomotion::walking(if t % 128 < 64 { 127 } else { -127 }, 0);
                goal.jump = match t % 80 {
                    0 => Jump::TAKE_OFF_AND_SUSTAIN,
                    1..=30 => Jump::SUSTAIN,
                    _ => Jump::NONE,
                };
                goal
            }),
        );
    }
    let mut times = Vec::with_capacity(300);
    for t in 0..360 {
        let start = Instant::now();
        sources.step(&mut game)?;
        if t >= 60 {
            times.push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    times.sort_by(f64::total_cmp);
    let airborne = (0..10000)
        .filter(|&i| game.ground(Key(i)).is_none())
        .count();
    assert!((5000..7000).contains(&airborne));
    println!(
        "median {:.6} p99 {:.6} worst {:.6} airborne {}",
        times[149], times[296], times[299], airborne
    );
    Ok(())
}
