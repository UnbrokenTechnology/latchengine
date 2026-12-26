//! Use the level tools without a schedule, then check the default assembly.
use latch_core::{
    glam::DVec3,
    level::{geometry::Solid, index::Index, motion::Scene, NORMAL},
    Body, Game, Key, LevelBox, Position, Velocity,
};

#[test]
fn geometry_index_and_sweep_agree() {
    let wall = Solid::new(0, LevelBox::meters([1.05, 0., 0.], [0.1, 4., 4.]).unwrap());
    let start = DVec3::new(60_000., 0., 0.);
    let travel = DVec3::new(20_000., 0., 0.);
    let contact = wall.contact(start, 60_000., 30_000.);
    assert_eq!(contact.gap, 10_000.);
    assert_eq!(contact.normal, -DVec3::X);
    let (t, hit) = wall.cast(start, travel, 60_000., 30_000.).unwrap();
    assert_eq!(t, 0.5);
    let area = wall.bounds();
    let index = Index::new([wall]);
    let mut ids = Vec::new();
    index.visit(area, |b| ids.push(b.id()));
    assert_eq!(ids, [0]);
    let (fraction, found) = Scene::new(&index)
        .sweep(
            Position::meters(0.6, 0., 0.).unwrap(),
            Velocity::new(20_000, 0, 0),
            Body::capsule(0.3, 1.8).unwrap(),
        )
        .unwrap();
    assert_eq!(fraction, t);
    assert_eq!(found.id, hit.id);
    assert_eq!(found.normal, hit.normal);
}

#[test]
fn direct_and_scheduled_motion_report_the_same_wall_floor_and_rest() {
    let floor = LevelBox::meters([0., -0.05, 0.], [10., 0.1, 10.]).unwrap();
    let wall = LevelBox::meters([1.05, 1., 0.], [0.1, 2., 4.]).unwrap();
    let index = Index::new([Solid::new(0, wall), Solid::new(3, floor)]);
    let scene = Scene::new(&index);
    let mut p = Position::meters(0., 0.9, 0.).unwrap();
    let mut body = Body::capsule(0.3, 1.8)
        .unwrap()
        .with_step_height(0.2)
        .unwrap();
    let mut game = Game::new();
    game.spawn_box(Key(3), floor).unwrap();
    game.spawn_box(Key(0), wall).unwrap();
    game.spawn_body(Key(9), p, body).unwrap();
    for tick in 0..50 {
        let desired = if tick < 4 {
            Velocity::new(20_000, 0, 0)
        } else {
            Velocity::default()
        };
        let result = scene.advance(p, desired, body);
        game.input(Key(9), desired);
        game.step().unwrap();
        assert_eq!(game.get::<Position>(Key(9)), Some(result.position));
        assert_eq!(game.get::<Velocity>(Key(9)), Some(result.velocity));
        assert_eq!(game.get::<Body>(Key(9)), Some(result.body));
        assert_eq!(result.ground().unwrap().body, 3);
        assert_eq!(result.ground().unwrap().normal, [0, NORMAL, 0]);
        if tick == 3 {
            let hit = result.hit().unwrap();
            assert_eq!(hit.body, 0);
            assert_eq!(hit.normal, [-NORMAL, 0, 0]);
        } else {
            assert!(result.hit().is_none());
        }
        body = result.body;
        p = result.position;
    }
    assert!(body.asleep());
}
