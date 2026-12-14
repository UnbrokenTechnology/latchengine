use latch_runtime::{Axis, Body, Key, LevelBox, Position, Room, Velocity};

#[test]
fn room_uses_level_contacts_and_keeps_a_locked_character_in_plane() -> latch_runtime::Result<()> {
    let mut room = Room::new(12., 8., 12.)?;
    room.lock_axis(Axis::Z);
    let floor = LevelBox::metres([0., -0.1, 0.], [8., 0.2, 3.])?;
    room.game.spawn_box(Key(3), floor)?;
    let start = Position::metres(0., 2., 0.)?;
    room.game
        .spawn_body(Key(4), start, Body::capsule(0.3, 1.8)?)?;
    room.game
        .input(Key(4), Velocity::metres_per_second(1., -1., 1.)?);
    for _ in 0..60 {
        room.game.step()?;
        assert_eq!(room.game.get::<Position>(Key(4)).unwrap().z, 0);
    }
    assert_eq!(room.game.ground(Key(4)).unwrap().body, Key(3));
    assert_eq!(room.game.get::<Position>(Key(4)).unwrap().y, 90_000);
    Ok(())
}
