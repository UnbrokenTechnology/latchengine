use latch_core::{
    define_component,
    scheduler::{Schedule, Simulation, System},
};
use latch_runtime::*;

#[derive(Clone, Copy, Default)]
#[repr(transparent)]
struct Cast(u8);
define_component!(Cast, "orchard.Cast");
impl Intent for Cast {}

#[derive(Clone, Copy)]
#[repr(transparent)]
struct Mana(u8);
define_component!(Mana, "orchard.Mana");

#[test]
fn a_game_verb_can_run_alongside_the_default_motor() -> Result<()> {
    let cast = System::new("cast")
        .reads::<Cast>()
        .writes::<Mana>()
        .each(|rows| {
            for (mana, goal) in rows.write::<Mana>()?.iter_mut().zip(rows.read::<Cast>()?) {
                mana.0 = mana.0.saturating_sub(goal.0);
            }
            Ok(())
        });
    let schedule = Schedule::build(vec![flat_motor(10., 8.)?, cast])?;
    let game = Game::from_simulation(Simulation::new(schedule, 0));
    let mut client = Client::new(game, Scene::new(10., 8., 8.)?);
    let actor = Key(17);
    client.game.spawn(
        actor,
        Walker::default()
            .at(Position::default())
            .with(Cast::default())
            .with(Mana(5)),
    )?;
    let cast = client.devices.bind(KeyCode::KeyQ, Cast(2));
    client.sources.possess(actor, cast);
    client
        .sources
        .possess(actor, ai(|_, _| Locomotion::walking(127, 0)));
    let tape = client.sources.record::<Cast>(actor);
    let before = client.game.simulation().save();
    client.devices.key(KeyCode::KeyQ, true);
    client.devices.key(KeyCode::KeyQ, false);
    client.advance(std::time::Duration::from_millis(64), |_, _| {})?;
    assert_eq!(client.game.get::<Mana>(actor).unwrap().0, 3);
    assert_eq!(client.game.get::<Position>(actor).unwrap().x, 16000);
    let expected = client.game.simulation().state_hash();
    client.game.restore(&before)?;
    client.sources.stop_recording::<Cast>(actor);
    client.sources.possess(actor, tape);
    for _ in 0..4 {
        client.sources.step(&mut client.game)?;
    }
    assert_eq!(client.game.simulation().state_hash(), expected);
    Ok(())
}
