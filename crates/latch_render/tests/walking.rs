use glam::{DQuat, DVec3 as V};
use latch_core::{Body, Game, Key, LevelBox, Position, Velocity};
use latch_render::{
    scene::{Scene, Shape},
    walking::{Event, Terrain, Travel, Walker},
};

fn steps(yaw: f64) -> Vec<LevelBox> {
    let axis = DQuat::from_rotation_y(yaw.to_radians()) * V::X;
    let slab = |x: f64, w: f64, y: f64| {
        LevelBox::metres((axis * x + V::Y * (y - 0.02)).to_array(), [w, 0.04, 3.])
            .unwrap()
            .rotated([0., yaw, 0.])
            .unwrap()
    };
    let mut v = vec![slab(-1., 2., 0.)];
    for i in 0..10 {
        v.push(slab(0.15 + 0.3 * i as f64, 0.3, 0.18 * (i + 1) as f64));
    }
    v.push(slab(4., 2., 1.8));
    v
}

#[test]
fn envelope_is_spatial_and_independent_of_storage_order() {
    for yaw in [0., 43., 90., 180., -90.] {
        let mut boxes = steps(yaw);
        boxes.reverse();
        let t = Terrain::new(boxes);
        let axis = DQuat::from_rotation_y(yaw.to_radians()) * V::X;
        let p = axis * 1.2 + V::Y * 0.9;
        let f = t.flight(p).unwrap();
        assert!(axis.dot(f.uphill) > 0.99999);
        assert!((f.height(p) - 0.90).abs() < 0.0001);
        assert!((f.height(p + axis.cross(V::Y)) - 0.90).abs() < 0.0001);
        assert!(f.height(-axis * 0.46).abs() < 0.0001);
        assert!((f.height(axis * 2.86) - 1.8).abs() < 0.0001);
        assert!(t.flight(p + axis.cross(V::Y) * 2.).is_none());
    }
}

#[test]
fn gaps_walls_misaligned_treads_and_ramps_do_not_bridge() {
    let p = V::new(1.35, 0.9, 0.);
    for replacement in [
        None,
        Some(LevelBox::metres([1.35, 0.88, 5.], [0.3, 0.04, 2.]).unwrap()),
        Some(LevelBox::metres([1.35, 0.88, 0.], [0.22, 0.04, 2.]).unwrap()),
    ] {
        let mut v = steps(0.);
        v.remove(5);
        v.extend(replacement);
        assert!(Terrain::new(v).flight(p).is_none());
    }
    let mut v = steps(0.);
    v.push(LevelBox::metres([1.35, 1.4, 0.], [0.08, 2.8, 3.]).unwrap());
    assert!(Terrain::new(v).flight(p).is_none());
    let t = Terrain::new([LevelBox::metres([0.; 3], [4., 0.1, 2.])
        .unwrap()
        .rotated([0., 0., 22.])
        .unwrap()]);
    assert!(t.flight(V::ZERO).is_none());
}

#[test]
fn kerb_settles_and_discontinuities_are_not_steps() {
    let t = Terrain::new([
        LevelBox::metres([-1., -0.05, 0.], [2., 0.1, 2.]).unwrap(),
        LevelBox::metres([1., 0.15, 0.], [2., 0.1, 2.]).unwrap(),
    ]);
    let mut w = Walker::default();
    w.advance(&t, -V::X * 0.01, Travel::Supported);
    let p = V::new(0.01, 0.2, 0.);
    w.advance(&t, p, Travel::Supported);
    assert!((0.0..0.06).contains(&w.frame(&t, 1.).eye_base.y));
    for _ in 0..35 {
        assert!(w.advance(&t, p, Travel::Supported).is_none());
    }
    assert!((w.frame(&t, 1.).eye_base.y - 0.2).abs() < 1e-5);
    assert!(w.advance(&t, p + V::Y * 0.1, Travel::Air).is_none());
    assert!(w.frame(&t, 1.).airborne);
    assert!(matches!(
        w.advance(&t, p, Travel::Supported),
        Some(Event::Landed)
    ));
    assert!(w.advance(&t, p + V::X * 0.1, Travel::Correction).is_none());
    assert!(w.advance(&t, V::ZERO, Travel::Warp).is_none());
    assert_eq!(w.frame(&t, 0.).eye_base, V::ZERO);
}

#[test]
fn contacts_hold_and_stops_on_nosings_do_not_retrigger() {
    let t = Terrain::new(steps(0.));
    for down in [false, true] {
        let mut w = Walker::with_legs(0.91).unwrap();
        let mut heights = vec![];
        for i in 0..=250 {
            let x =
                if down { 3.9 } else { -0.9 } + 0.0192 * (i as f64) * if down { -1. } else { 1. };
            let y = ((x / 0.3).floor() + 1.).clamp(0., 10.) * 0.18;
            let p = V::new(x, y, 0.);
            if let Some(Event::Contact { point, .. }) = w.advance(&t, p, Travel::Supported) {
                heights.push((point.y / 0.18).round() as i32);
            }
            let before = w.frame(&t, 0.).pose.unwrap();
            for alpha in [0.25, 0.5, 0.75, 1.] {
                let pose = w.frame(&t, alpha).pose.unwrap();
                for (a, b) in before.legs.iter().zip(pose.legs) {
                    if a.planted && b.planted {
                        assert!(a.foot.distance(b.foot) < 1e-8);
                    }
                    assert!((b.hip.distance(b.knee) - 0.455).abs() < 0.001);
                    for dx in [-0.094, 0., 0.094] {
                        let y = t.floor(b.foot + V::X * dx, 0.4, 0.5).unwrap_or(-5.);
                        assert!(y <= b.foot.y + 0.001, "{b:?}");
                    }
                }
            }
        }
        for h in 1..10 {
            assert!(heights.contains(&h), "{heights:?}");
        }
        let edge = V::new(1.2, 0.9, 0.);
        w.advance(&t, edge, Travel::Warp);
        for _ in 0..50 {
            assert!(w.advance(&t, edge, Travel::Uncertain).is_none());
            assert!(!w.frame(&t, 1.).airborne);
        }
    }
}

#[test]
fn scene_does_not_write_state_or_duplicate_contacts_across_replay() {
    let mut g = Game::new();
    let mut s = Scene::new(20., 10., 20.).unwrap();
    let k = Key(0);
    for (i, b) in steps(0.).into_iter().enumerate() {
        g.spawn_box(Key(i as u64 + 1), b).unwrap();
    }
    g.spawn_body(
        k,
        Position::metres(-0.9, 0.9, 0.).unwrap(),
        Body::capsule(0.3, 1.8).unwrap(),
    )
    .unwrap();
    s.walker(k, 0.91, 0x008877).unwrap();
    s.follow(k);
    s.capture(g.simulation());
    let save = g.simulation().save();
    for replay in [false, true] {
        if replay {
            g.restore(&save).unwrap();
            s.capture(g.simulation());
        }
        for _ in 0..170 {
            let mut v = Velocity::metres_per_second(1.2, 0., 0.).unwrap();
            v.y = g.get::<Velocity>(k).unwrap().y;
            g.input(k, v);
            g.step().unwrap();
            let hash = g.simulation().state_hash();
            s.capture(g.simulation());
            s.capture(g.simulation());
            assert!(s.walking_pose(k, 0.4).is_some());
            assert_eq!(hash, g.simulation().state_hash());
        }
        if replay {
            assert_eq!(s.footfalls().count(), 0);
        } else {
            assert!(s.footfalls().count() > 5);
        }
    }
    assert!(s.walker(k, f64::NAN, 0).is_err());
}

#[test]
fn attached_parts_share_one_plain_beat_and_an_off_switch() {
    let mut g = Game::new();
    let mut s = Scene::new(10., 10., 10.).unwrap();
    g.spawn_box(
        Key(1),
        LevelBox::metres([0., -0.1, 0.], [10., 0.2, 3.]).unwrap(),
    )
    .unwrap();
    let k = Key(2);
    g.spawn_body(
        k,
        Position::metres(0., 0.9, 0.).unwrap(),
        Body::capsule(0.3, 1.8).unwrap(),
    )
    .unwrap();
    s.follow(k);
    for _ in 0..2 {
        s.attach(k, Position::default(), Shape::sphere(0.2, 0))
            .unwrap();
    }
    s.capture(g.simulation());
    for enabled in [true, false] {
        s.weight_shift(k, enabled);
        for _ in 0..40 {
            g.input(k, Velocity::metres_per_second(1., 0., 0.).unwrap());
            g.step().unwrap();
            s.capture(g.simulation());
        }
        assert_eq!(s.footfalls().count(), enabled as usize);
    }
}

#[test]
fn missing_floor_produces_misses_never_invented_contacts() {
    let t = Terrain::default();
    let mut w = Walker::with_legs(0.8).unwrap();
    let mut misses = 0;
    for i in 0..75 {
        let p = V::X * (0.02 * i as f64);
        if let Some(e) = w.advance(&t, p, Travel::Supported) {
            assert!(matches!(e, Event::MissedPlant { .. }));
            misses += 1;
        }
    }
    assert!(misses >= 2);
    w.advance(&t, V::new(1.5, -0.02, 0.), Travel::Uncertain);
    assert!(w.frame(&t, 1.).airborne);
}

#[test]
fn plain_shape_settles_while_eye_stays_on_the_line() {
    let t = Terrain::new(steps(0.));
    let mut w = Walker::default();
    let p = V::new(0.15, 0.18, 0.);
    for _ in 0..40 {
        w.advance(&t, p, Travel::Supported);
    }
    let f = w.frame(&t, 1.);
    assert!((f.body_base.y - 0.18).abs() < 1e-6);
    assert!((f.eye_base.y - 0.27).abs() < 1e-6);
}

#[test]
fn moving_boxes_do_not_change_other_poses_or_contacts() {
    fn trace(door_distance: Option<f64>) -> Vec<(latch_render::walking::Pose, usize)> {
        let mut game = Game::new();
        let mut scene = Scene::new(200., 20., 200.).unwrap();
        let player = Key(20);
        for (index, shape) in steps(0.).into_iter().enumerate() {
            game.spawn_box(Key(index as u64), shape).unwrap();
        }
        let door = |tick: f64| {
            LevelBox::metres(
                [tick * 0.01, 1., door_distance.unwrap_or(80.)],
                [0.3, 2., 0.2],
            )
            .unwrap()
        };
        game.spawn_box(Key(21), door(0.)).unwrap();
        game.spawn_body(
            player,
            Position::metres(-0.9, 0.9, 0.).unwrap(),
            Body::capsule(0.3, 1.8).unwrap(),
        )
        .unwrap();
        scene.follow(player);
        scene.walker(player, 0.91, 0).unwrap();
        (0..260)
            .map(|tick| {
                if door_distance.is_some() {
                    game.input(Key(21), door(tick as f64));
                }
                let mut velocity = Velocity::metres_per_second(
                    if (108..145).contains(&tick) { 0. } else { 1.2 },
                    0.,
                    0.,
                )
                .unwrap();
                velocity.y = game.get::<Velocity>(player).unwrap().y;
                game.input(player, velocity);
                game.step().unwrap();
                scene.capture(game.simulation());
                let pose = scene.walking_pose(player, 0.75).unwrap();
                (pose, scene.footfalls().count())
            })
            .collect()
    }
    let reference = trace(None);
    assert!(reference.iter().map(|sample| sample.1).sum::<usize>() > 6);
    for distance in [80., 1.8] {
        for (tick, (expected, actual)) in reference.iter().zip(trace(Some(distance))).enumerate() {
            assert_eq!(*expected, actual, "tick {tick} at {distance}m");
        }
    }
}

#[test]
fn sudden_stop_after_a_bound_stands_tall_on_both_soles() {
    let terrain = Terrain::new(steps(0.));
    for stop in [1.05, 1.2, 3.55] {
        let mut walker = Walker::with_legs(0.91).unwrap();
        for tick in -20..=70 {
            let x = stop + 0.096 * tick.min(0) as f64;
            let bottom = V::new(x, ((x / 0.3).floor() + 1.).clamp(0., 10.) * 0.18, 0.);
            let event = walker.advance(&terrain, bottom, Travel::Supported);
            if tick >= 6 {
                let pose = walker.frame(&terrain, 1.).pose.unwrap();
                assert!(
                    pose.legs.iter().any(|leg| leg.planted),
                    "stop {stop}, tick {tick}"
                );
            }
            if tick > 0 {
                assert!(event.is_none());
            }
        }
        let pose = walker.frame(&terrain, 1.).pose.unwrap();
        for leg in pose.legs {
            assert!(leg.planted, "{stop} {leg:?}");
            assert!(leg.foot.with_y(0.).distance(leg.hip.with_y(0.)) < 0.13);
            assert!((terrain.floor(leg.foot, 0.03, 0.03).unwrap() - leg.foot.y).abs() < 0.001);
            assert!(leg.hip.distance(leg.foot + V::Y * 0.065 * pose.length) > 0.99 * pose.length);
        }
    }
}

#[test]
fn stacked_flights_and_long_probes_choose_the_correct_storey() {
    let mut boxes = steps(0.);
    for index in 0..10 {
        boxes.push(
            LevelBox::metres(
                [
                    0.15 + 0.3 * index as f64,
                    6.98 + 0.14 * (index + 1) as f64,
                    0.,
                ],
                [0.3, 0.04, 2.],
            )
            .unwrap(),
        );
    }
    boxes.push(LevelBox::metres([-1., 6.98, 0.], [2., 0.04, 2.]).unwrap());
    let terrain = Terrain::new(boxes);
    let point = V::new(1.35, 0.9, 0.);
    assert!((terrain.flight(point).unwrap().rise - 0.18).abs() < 0.001);
    assert!((terrain.flight(point.with_y(7.7)).unwrap().rise - 0.14).abs() < 0.001);
    assert!((terrain.floor(point, 10., 0.).unwrap() - 7.7).abs() < 0.001);
}

#[test]
fn split_level_stance_extends_only_the_lower_leg() {
    let terrain = Terrain::new(steps(0.));
    let mut walker = Walker::with_legs(0.91).unwrap();
    let bottom = V::new(1.2, 0.9, 0.);
    for _ in 0..60 {
        walker.advance(&terrain, bottom, Travel::Supported);
    }
    let pose = walker.frame(&terrain, 1.).pose.unwrap();
    let mut legs = pose.legs;
    legs.sort_by(|a, b| a.foot.y.total_cmp(&b.foot.y));
    let [lower, upper] = legs;
    assert!(lower.planted && upper.planted);
    assert!((upper.foot.y - lower.foot.y - 0.18).abs() < 0.001);
    let extension = |leg: latch_render::walking::Leg| {
        leg.hip.distance(leg.foot + V::Y * pose.ankle_height()) / pose.length
    };
    assert!(extension(lower) > 0.99 && extension(upper) < 0.85);
}

#[test]
fn custom_figure_blends_in_and_drops_the_despawned_pose() {
    use latch_core::{
        ecs::EntityBuilder,
        scheduler::{Schedule, Simulation, TickInputs},
    };
    use latch_render::scene::{Figure, Joint, Side};
    let mut simulation = Simulation::new(Schedule::build(vec![]).unwrap(), 0);
    let mut scene = Scene::new(100., 20., 100.).unwrap();
    let key = Key(9);
    let mut figure = Figure::default();
    for side in [Side::Left, Side::Right] {
        for joint in [Joint::Thigh(side), Joint::Shin(side)] {
            figure.part(joint, (0., 0., 0.), Shape::capsule(0.08, 0.46, 0));
        }
    }
    scene.figure(key, figure).unwrap();
    simulation
        .spawn(
            key,
            EntityBuilder::new()
                .with(Position::default())
                .with(Body::capsule(0.3, 1.8).unwrap()),
        )
        .unwrap();
    scene.camera.distance = 40.;
    scene.capture(&simulation);
    let far = scene.walking_pose(key, 1.).unwrap();
    assert!((far.length - 0.60).abs() < 0.00001);
    assert!((far.ankle_height() - 0.08).abs() < 0.00001);
    scene.camera.distance = 6.;
    let mut previous = far;
    for _ in 0..14 {
        simulation.tick(&TickInputs::new()).unwrap();
        scene.capture(&simulation);
        let next = scene.walking_pose(key, 1.).unwrap();
        assert!(next.hips.distance(previous.hips) < 0.02);
        previous = next;
    }
    assert!(previous.hips.distance(far.hips) > 0.03);
    simulation.despawn(key).unwrap();
    simulation.tick(&TickInputs::new()).unwrap();
    scene.capture(&simulation);
    assert!(scene.walking_pose(key, 1.).is_none());
}

#[test]
fn crossing_cache_boundaries_keeps_the_grade_and_replacing_support_eases() {
    let flight = |lift: f64| {
        let approach = LevelBox::metres([-1., lift - 0.02, 0.], [2., 0.04, 2.]).unwrap();
        Terrain::new(std::iter::once(approach).chain((0..60).map(|index| {
            LevelBox::metres(
                [
                    0.15 + 0.3 * index as f64,
                    lift + 0.18 * (index + 1) as f64 - 0.02,
                    0.,
                ],
                [0.3, 0.04, 2.],
            )
            .unwrap()
        })))
    };
    let terrain = flight(0.);
    let mut walker = Walker::default();
    let mut bottom = V::ZERO;
    for sample in 0..400 {
        let x = 0.5 + sample as f64 * 0.04;
        bottom = V::new(x, ((x / 0.3).floor() + 1.) * 0.18, 0.);
        walker.advance(&terrain, bottom, Travel::Supported);
        assert!(
            (walker.frame(&terrain, 1.).eye_base.y - (x + 0.3) * 0.6).abs() < 0.0001,
            "{x}"
        );
    }
    let raised = flight(0.12);
    let before = walker.frame(&terrain, 1.).eye_base.y;
    bottom.y += 0.12;
    walker.advance(&raised, bottom, Travel::Supported);
    assert!((0.0..0.025).contains(&(walker.frame(&raised, 1.).eye_base.y - before)));
    for _ in 0..35 {
        walker.advance(&raised, bottom, Travel::Supported);
    }
    assert!((walker.frame(&raised, 1.).eye_base.y - before - 0.12).abs() < 0.0001);
}

#[test]
fn deep_rewind_and_new_simulation_start_a_fresh_walk() {
    let player = Key(1);
    let course = || {
        let mut game = Game::new();
        game.spawn_box(
            Key(2),
            LevelBox::metres([0., -0.1, 0.], [40., 0.2, 4.]).unwrap(),
        )
        .unwrap();
        game.spawn_body(
            player,
            Position::metres(0., 0.9, 0.).unwrap(),
            Body::capsule(0.3, 1.8).unwrap(),
        )
        .unwrap();
        game
    };
    let mut scene = Scene::new(50., 10., 10.).unwrap();
    scene.walker(player, 0.91, 0xffad26).unwrap();
    scene.follow(player);
    let mut walk = |game: &mut Game, ticks| {
        scene.capture(game.simulation());
        let mut contacts = 0;
        for _ in 0..ticks {
            game.input(player, Velocity::metres_per_second(1.5, 0., 0.).unwrap());
            game.step().unwrap();
            scene.capture(game.simulation());
            contacts += scene
                .footfalls()
                .filter(|(_, event)| matches!(event, Event::Contact { .. }))
                .count();
        }
        contacts
    };
    let mut game = course();
    let start = game.simulation().save();
    assert!(walk(&mut game, 300) > 4);
    game.restore(&start).unwrap();
    assert!(walk(&mut game, 90) > 0, "old save remained silent");
    assert!(
        walk(&mut course(), 90) > 0,
        "new simulation remained silent"
    );
}
