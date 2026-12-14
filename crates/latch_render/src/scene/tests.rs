use super::*;
use latch_core::{
    ecs::EntityBuilder,
    scheduler::{Schedule, TickInputs},
    Game, Velocity,
};

fn dot() -> Shape {
    Shape::sphere(0.25, 0x102030)
}
#[test]
fn interpolate_motion_but_snap_warps_and_clamp_the_camera() {
    let mut game = Game::new();
    let key = Key(1);
    game.spawn_mover(key, Velocity::metres_per_second(2.5, 0., 0.).unwrap())
        .unwrap();
    let mut scene = Scene::new(12., 4.5, 12.).unwrap();
    scene.attach(key, Position::default(), dot()).unwrap();
    scene.follow(key);
    scene.orthographic(Axis::Z);
    scene.capture(game.simulation());
    game.step().unwrap();
    scene.capture(game.simulation());
    scene.attach(key, Position::default(), dot()).unwrap();
    scene.capture(game.simulation());
    assert_eq!(scene.items[0].motion.at(0.5).x, 0.02);
    assert!((scene.centre.at(0.5).x - 0.004).abs() < 1e-10);
    for x in [5., -5.] {
        scene.mark_teleport(key);
        game.input(key, Position::metres(x, 0., 0.).unwrap());
        game.step().unwrap();
        scene.capture(game.simulation());
        assert_eq!(scene.centre.at(0.).x, x.signum() * 2.);
        assert_eq!(scene.items[0].motion.at(0.).x, x + 0.04);
    }
}

#[test]
fn wall_corrections_slide_and_stop_without_snapping() {
    let mut game = Game::new();
    let key = Key(1);
    let mut scene = Scene::new(12., 4.5, 12.).unwrap();
    scene.attach(key, Position::default(), dot()).unwrap();
    game.spawn_mover(key, Velocity::new(4000, 0, 0)).unwrap();
    scene.capture(game.simulation());
    // A wall limits x to 2 cm despite a requested 4 cm displacement.
    for (y, mid_y) in [(0, 0.), (4000, 0.02), (8000, 0.06)] {
        game.input(key, Position { x: -2000, y, z: 0 });
        game.step().unwrap();
        scene.capture(game.simulation());
        assert_eq!(
            scene.items[0].motion.at(0.5),
            DVec3::new(if y == 0 { 0.01 } else { 0.02 }, mid_y, 0.)
        );
    }
}

#[test]
fn position_only_steps_short_teleport_and_same_tick_restore() {
    let key = Key(42);
    let mut scene = Scene::new(12., 4.5, 12.).unwrap();
    let mut game = Game::new();
    game.spawn(key, EntityBuilder::new().with(Position::default()))
        .unwrap();
    scene.attach(key, Position::default(), dot()).unwrap();
    scene.capture(game.simulation());
    for (i, x) in [1., 2., 3., 11.].into_iter().enumerate() {
        game.inputs_at(i as u64)
            .unwrap()
            .set(key, Position::metres(x, 0., 0.).unwrap());
    }
    game.advance_with(std::time::Duration::from_millis(64), |_, state| {
        scene.capture(state)
    })
    .unwrap();
    assert_eq!(scene.items[0].motion.at(0.5).x, 7.);
    let saved = game.simulation().save();
    let hash = game.simulation().state_hash();
    game.restore(&saved).unwrap();
    scene.capture(game.simulation());
    assert_eq!(scene.items[0].motion.at(0.).x, 11.);
    assert_eq!(hash, game.simulation().state_hash());
    game.input(key, Position::metres(11.03, 0., 0.).unwrap());
    scene.mark_teleport(key);
    game.step().unwrap();
    scene.capture(game.simulation());
    assert_eq!(scene.items[0].motion.at(0.).x, 11.03);
}

#[test]
fn replacing_a_key_even_one_velocity_step_away_starts_fresh() {
    let key = Key(2);
    let mut sim = Simulation::new(
        Schedule::build(vec![latch_core::game::movement()]).unwrap(),
        0,
    );
    let mover = || {
        EntityBuilder::new()
            .with(Position::default())
            .with(Velocity::new(4000, 0, 0))
    };
    let mut scene = Scene::new(12., 4.5, 12.).unwrap();
    scene.attach(key, Position::default(), dot()).unwrap();
    sim.spawn(key, mover()).unwrap();
    scene.capture(&sim);
    sim.despawn(key).unwrap();
    sim.spawn(key, mover()).unwrap();
    sim.tick(&TickInputs::default()).unwrap();
    scene.capture(&sim);
    assert_eq!(scene.items[0].motion.at(0.).x, 0.04);
}

#[test]
fn cull_only_fully_hidden_shapes() {
    let mut scene = Scene::new(12., 4.5, 12.).unwrap();
    scene.orthographic(Axis::Z);
    for x in [-4.25, 4.2, 4.25001] {
        scene
            .place(Position::metres(x, 0., 0.).unwrap(), dot())
            .unwrap();
    }
    scene
        .place(
            Position::metres(0., -2.3, 0.).unwrap(),
            Shape::cuboid((1., 0.2, 1.), 0),
        )
        .unwrap();
    scene.attach(Key(99), Position::default(), dot()).unwrap();
    let frustum = Frustum::new(scene.camera.view(Vec3::ZERO, 16. / 9., scene.half).0);
    let mut bins = Default::default();
    scene.extract(0., &frustum, &frustum, &mut bins);
    assert_eq!(bins[0].len() + bins[1].len(), 3);
    assert_eq!(bins[1][0].colour, [16, 32, 48, 0]);
    assert_eq!(bins[0][0].colour, [0; 4]);
}

#[test]
fn perspective_rejects_behind_and_beyond_far_plane() {
    let c = Camera::default();
    for aspect in [0.4, 1., 16. / 9., 4.] {
        let (m, eye) = c.view(Vec3::ZERO, aspect, Vec3::ONE);
        let f = Frustum::new(m);
        assert!(f.sees(Vec3::ZERO, Vec3::ONE));
        assert!(!f.sees(eye * 2., Vec3::ONE));
        assert!(!f.sees(-eye * 100., Vec3::ONE));
    }
}

#[test]
fn supported_height_is_shared_replaceable_and_never_changes_physics() {
    use latch_core::{
        character::{CharacterSettings, Locomotion},
        Body, LevelBox,
    };
    let key = Key(1);
    let mut game = Game::new();
    let mut view = Scene::new(30., 20., 10.).unwrap();
    let mut exact = Scene::new(30., 20., 10.).unwrap();
    exact.supported_height = |_, y| y;
    for scene in [&mut view, &mut exact] {
        scene.attach(key, Position::default(), dot()).unwrap();
        scene.follow(key);
    }
    for i in 0..=10 {
        let x = if i == 0 { -1. } else { 0.2 * i as f64 - 0.1 };
        let width = if i == 0 { 2. } else { 0.2 };
        game.spawn_box(
            Key(10 + i),
            LevelBox::metres([x, 0.3 * i as f64 - 0.1, 0.], [width, 0.2, 4.]).unwrap(),
        )
        .unwrap();
    }
    let start = Position::metres(-0.9, 0.9, 0.).unwrap();
    let settings = CharacterSettings {
        speed: 6.,
        return_below: Some(-3.),
        ..Default::default()
    };
    game.spawn(key, settings.at(start).unwrap()).unwrap();
    game.step().unwrap();
    let saved = game.simulation().save();
    let mut worst = [0.0f64; 2];
    let mut dropped = false;
    let mut returned = false;
    game.input(key, Locomotion::walking(127, 0));
    for _ in 0..100 {
        let pos = game.get::<Position>(key).unwrap();
        let y = xyz(pos).y;
        let hash = game.simulation().state_hash();
        for scene in [&mut view, &mut exact] {
            scene.capture(game.simulation());
            assert_eq!(scene.focus(0.5).y, scene.items[0].motion.at(0.5).y as f32);
        }
        assert_eq!(hash, game.simulation().state_hash());
        assert_eq!(exact.items[0].motion.current.y, y);
        let motion = view.items[0].motion;
        if !game.get::<Body>(key).unwrap().is_supported() {
            dropped = true;
            assert_eq!(motion.current.y, y);
        } else if dropped {
            assert_eq!(motion.previous, motion.current);
            assert_eq!(motion.current.y, y);
            returned = true;
            break;
        } else {
            for (i, scene) in [&exact, &view].iter().enumerate() {
                let m = scene.items[0].motion;
                worst[i] = worst[i].max((m.current.y - m.previous.y).abs());
            }
        }
        game.step().unwrap();
    }
    println!("peak vertical delta, exact and shown {worst:?}");
    assert!(returned && worst[0] > 0.2 && worst[1] < 0.16);
    game.restore(&saved).unwrap();
    view.capture(game.simulation());
    assert_eq!(view.items[0].motion.at(0.), xyz(start));
    assert_eq!(view.centre.at(0.), xyz(start));
    view.mark_teleport(key);
    let high = Position::metres(1.9, 3.9, 0.).unwrap();
    game.input(key, high);
    game.step().unwrap();
    view.capture(game.simulation());
    assert_eq!(view.items[0].motion.at(0.), xyz(high));
    assert_eq!(view.centre.at(0.), xyz(high));
}
