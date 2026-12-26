//! cargo run --release -p latch_core --example solid_level
use latch_core::{Body, Game, Key, LevelBox, Position, Velocity};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut game = Game::new();
    game.spawn_box(Key(1), LevelBox::meters([-3., -0.05, 0.], [2., 0.1, 4.])?)?;
    game.spawn_box(Key(2), LevelBox::meters([-1., -0.05, 0.], [2., 0.1, 4.])?)?;
    // Top face runs from (0,0) to (4,2) in the XY plane.
    let angle = 0.5_f64.atan();
    let ramp = LevelBox::meters(
        [2. + 0.05 * angle.sin(), 1. - 0.05 * angle.cos(), 0.],
        [4. / angle.cos(), 0.1, 4.],
    )?
    .rotated([0., 0., angle.to_degrees()])?;
    game.spawn_box(Key(3), ramp)?;
    game.spawn_box(Key(4), LevelBox::meters([8., -1.05, 0.], [8., 0.1, 4.])?)?;
    let player = Key(5);
    game.spawn_body(
        player,
        Position::meters(-3., 0.9, 0.)?,
        Body::capsule(0.3, 1.8)?,
    )?;
    game.input(player, Velocity::meters_per_second(3.125, 0., 0.)?);
    println!("tick,x_units,y_units,z_units,ground_key,asleep");
    let mut supports = Vec::new();
    for tick in 1..=260 {
        if tick == 211 {
            game.input(player, Velocity::default());
        }
        game.step()?;
        let p = game.get::<Position>(player).unwrap();
        let support = game.ground(player).map_or(0, |g| g.body.0);
        if supports.last() != Some(&support) {
            supports.push(support);
        }
        let asleep = game.get::<Body>(player).unwrap().asleep();
        println!("{tick},{},{},{},{support},{asleep}", p.x, p.y, p.z);
    }
    assert_eq!(supports, [1, 2, 3, 0, 4]);
    assert!(game.get::<Body>(player).unwrap().asleep());
    Ok(())
}
