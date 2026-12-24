use latch_core::{
    ecs::EntityBuilder,
    level::{self, NORMAL},
    scheduler::{Schedule, Simulation, TickInputs},
    Body, Game, Key, LevelBox, Position, Velocity,
};

const PLAYER: Key = Key(20);
const TICK_SECS: f64 = latch_core::time::TICK_DURATION.as_secs_f64();
fn block(p: [f64; 3], size: [f64; 3]) -> LevelBox {
    LevelBox::metres(p, size).unwrap()
}
fn at([x, y, z]: [f64; 3]) -> Position {
    Position::metres(x, y, z).unwrap()
}
fn capsule() -> Body {
    Body::capsule(0.3, 1.8).unwrap()
}
fn body(game: &mut Game, p: [f64; 3], b: Body) {
    game.spawn_body(PLAYER, at(p), b).unwrap();
}
fn pos(game: &Game) -> Position {
    game.get(PLAYER).unwrap()
}
fn go(game: &mut Game, x: f64, y: f64, z: f64) {
    game.input(PLAYER, Velocity::metres_per_second(x, y, z).unwrap());
}
/// What the player stands on, as a unit vector.
fn normal(g: &Game) -> [f64; 3] {
    let normal = g.ground(PLAYER).unwrap().normal;
    normal.map(|c| f64::from(c) / f64::from(NORMAL))
}
fn ticks(game: &mut Game, n: usize) {
    for _ in 0..n {
        game.step().unwrap()
    }
}
fn floor(x: f64, top: f64) -> LevelBox {
    block([x, top - 0.05, 0.], [4., 0.1, 4.])
}

#[test]
fn gravity_and_ranges() {
    for (gravity, expected) in [
        (None, -251),
        (Some(0.), 0),
        (Some(-5.), -128),
        (Some(5.), 128),
    ] {
        let mut game = Game::new();
        let b = gravity.map_or(capsule(), |g| capsule().with_gravity(g).unwrap());
        body(&mut game, [0.; 3], b);
        ticks(&mut game, 1);
        assert_eq!(pos(&game).y, expected);
        assert!(game.ground(PLAYER).is_none());
    }
    assert!(Body::capsule(1., 1.).is_err());
    assert!(Body::sphere(0.).is_err());
    assert!(capsule().with_gravity(f64::NAN).is_err());
    assert!(capsule().with_slope_limit(90.).is_err());
    assert!(capsule().with_step_height(-0.1).is_err());
    assert!(LevelBox::metres([0.; 3], [1., 1., 0.]).is_err());
    assert!(floor(0., 0.).rotated([0., f64::INFINITY, 0.]).is_err());
}

#[test]
fn thin_floor_wall_and_ceiling_at_speed() {
    for (b, h, r) in [
        (Body::sphere(0.025).unwrap(), 0.025, 0.025),
        (capsule(), 0.9, 0.3),
        (Body::capsule(0.03, 0.16).unwrap(), 0.08, 0.03),
    ] {
        let mut game = Game::new();
        game.spawn_box(Key(0), floor(0., 0.)).unwrap();
        game.spawn_box(Key(1), block([0., 1., 0.01], [4., 4., 0.02]))
            .unwrap();
        game.spawn_box(Key(2), floor(0., 2.1)).unwrap();
        body(&mut game, [0., h + 0.12, -r - 0.1], b);
        go(&mut game, 0., -30., 20.);
        ticks(&mut game, 1);
        assert_eq!(pos(&game), at([0., h, -r]));
        assert_eq!(game.ground(PLAYER).unwrap().body, Key(0));
        go(&mut game, 0., 30., 0.);
        ticks(&mut game, 1);
        assert!(game.ground(PLAYER).is_none());
        for _ in 0..12 {
            assert!(pos(&game).y <= at([0., 2. - h, 0.]).y);
            ticks(&mut game, 1);
        }
    }
}

#[test]
fn sphere_contacts_edges_and_corners_without_a_square_invisible_margin() {
    for z in [0., 1.12] {
        let mut game = Game::new();
        game.spawn_box(Key(1), block([0., -0.5, 0.], [2., 1., 2.]))
            .unwrap();
        let dz = (z - 1.0_f64).max(0.);
        let y = (0.3_f64.powi(2) - 0.12_f64.powi(2) - dz * dz).sqrt();
        body(
            &mut game,
            [1.12, y + 0.00251, z],
            Body::sphere(0.3).unwrap(),
        );
        ticks(&mut game, 1);
        let normal = normal(&game);
        assert!((normal[0] - 0.4).abs() < 0.0001);
        assert!((normal[2] - dz / 0.3).abs() < 0.0001);
    }
    let mut g = Game::new();
    g.spawn_box(Key(1), block([0., 0., 0.], [2.; 3])).unwrap();
    body(&mut g, [1.25, 1.1, 1.25], capsule());
    go(&mut g, 0., -30., 0.);
    ticks(&mut g, 2);
    assert!(pos(&g).y < 20000);
}

#[test]
fn capsule_shaft_hits_a_rotated_rail_between_the_caps() {
    let mut g = Game::new();
    g.spawn_box(
        Key(1),
        block([0., 1., 0.], [3., 0.08, 0.04])
            .rotated([0., 45., 0.])
            .unwrap(),
    )
    .unwrap();
    body(&mut g, [-0.4, 1., -0.4], capsule());
    go(&mut g, 20., 0., 20.);
    ticks(&mut g, 2);
    let p = pos(&g);
    assert!(
        (p.x + 22627).abs() <= 1 && (p.z + 22627).abs() <= 1,
        "{p:?}"
    );
    assert!(g.ground(PLAYER).is_none());
}

#[test]
fn flush_tiles_do_not_slow_movers() {
    for (b, height) in [
        (capsule(), 0.9),
        (Body::sphere(0.3).unwrap(), 0.3),
        (Body::sphere(0.005).unwrap(), 0.005),
    ] {
        for speed in [0.625, 3.125, 20.] {
            let mut g = Game::new();
            for i in -3..=3 {
                g.spawn_box(Key((3 - i) as u64), floor(2. + 4. * i as f64, 0.))
                    .unwrap();
            }
            body(&mut g, [-1., height, 0.], b);
            go(&mut g, speed, 0., 0.);
            for i in 1..=(10. / (speed * TICK_SECS)) as i32 {
                ticks(&mut g, 1);
                assert_eq!(
                    pos(&g),
                    at([-1. + speed * TICK_SECS * i as f64, height, 0.]),
                    "tick {i}"
                );
                assert_eq!(normal(&g), [0., 1., 0.]);
            }
        }
    }
}

#[test]
fn slope_rest_descent_and_jump() {
    let mut g = Game::new();
    g.spawn_box(
        Key(2),
        block([0.; 3], [10., 0.2, 8.])
            .rotated([0., 0., 30.])
            .unwrap(),
    )
    .unwrap();
    body(&mut g, [0., 2., 0.], capsule());
    ticks(&mut g, 100);
    let start = pos(&g);
    for _ in 0..120 {
        ticks(&mut g, 1);
        assert_eq!(pos(&g), start);
    }
    assert!(g.get::<Body>(PLAYER).unwrap().asleep());
    go(&mut g, -4., 0., 1.);
    for i in 1..=40 {
        ticks(&mut g, 1);
        let normal = normal(&g);
        assert!((normal[0] + 0.5).abs() < 1e-7);
        assert!((pos(&g).y - start.y + (6400. * i as f64 / 3f64.sqrt()).round() as i32).abs() <= 2);
    }
    assert!(!g.get::<Body>(PLAYER).unwrap().asleep());
    go(&mut g, 0., 5., 0.);
    ticks(&mut g, 1);
    assert!(g.ground(PLAYER).is_none());
}

#[test]
fn steep_grades_are_not_walkable() {
    for limit in [45., 70.] {
        let mut g = Game::new();
        g.spawn_box(
            Key(1),
            block([0.; 3], [12., 0.2, 5.])
                .rotated([0., 0., 60.])
                .unwrap(),
        )
        .unwrap();
        body(
            &mut g,
            [0., 1.4, 0.],
            capsule().with_slope_limit(limit).unwrap(),
        );
        ticks(&mut g, 40);
        assert_eq!(g.ground(PLAYER).is_some(), limit > 60.);
    }
}

#[test]
fn steps_need_clearance_a_tread_and_support() {
    for (height, ceiling, climb) in [
        (0.15, false, true),
        (0.3, false, true),
        (0.31, false, false),
        (0.2, true, false),
    ] {
        let mut g = Game::new();
        g.spawn_box(Key(1), floor(-2., 0.)).unwrap();
        g.spawn_box(Key(2), block([2., height / 2., 0.], [4., height, 4.]))
            .unwrap();
        if ceiling {
            g.spawn_box(Key(3), floor(0., 1.98)).unwrap();
        }
        body(&mut g, [-1., 0.9, 0.], capsule());
        go(&mut g, 2.5, 0., 0.);
        ticks(&mut g, 50);
        if climb {
            assert_eq!(pos(&g), at([1., 0.9 + height, 0.]), "height {height}");
        } else {
            assert!(pos(&g).x < 0, "{height} {ceiling} {:?}", pos(&g));
        }
    }
}

#[test]
fn removing_support_wakes_sleepers_and_restore_rebuilds_the_index() {
    let mut g = Game::new();
    g.spawn_box(Key(1), floor(0., 0.)).unwrap();
    body(&mut g, [0., 1., 0.], capsule());
    ticks(&mut g, 80);
    let snap = g.simulation().save();
    assert!(g.get::<Body>(PLAYER).unwrap().asleep());
    for _ in 0..2 {
        g.input(Key(1), floor(0., -2.));
        ticks(&mut g, 1);
        assert_eq!(pos(&g).y, 90000 - 251);
        assert!(g.ground(PLAYER).is_none());
        assert!(!g.get::<Body>(PLAYER).unwrap().asleep());
        g.restore(&snap).unwrap();
        ticks(&mut g, 1);
        assert_eq!(pos(&g).y, 90000);
    }
}

#[derive(Clone, Copy)]
#[repr(transparent)]
struct Colour(u32);
latch_core::define_component!(Colour, "solid_level_test.Colour");

fn server() -> Simulation {
    Simulation::new(Schedule::build(vec![level::movement()]).unwrap(), 7)
}

fn populate(sim: &mut Simulation, side: Option<u64>, reversed: bool, paint: bool) {
    for row in 0..258 {
        let i = if reversed { 257 - row } else { row };
        if side.is_some_and(|s| i % 2 != s) {
            continue;
        }
        let entity = if i < 2 {
            EntityBuilder::new().with(floor(if i == 0 { -2. } else { 2. }, 0.))
        } else {
            let shape = if i % 3 == 0 {
                capsule()
            } else {
                Body::sphere(0.1).unwrap()
            };
            EntityBuilder::new()
                .with(at([
                    -1.5,
                    1. + i as f64 * 0.01,
                    (i % 30) as f64 * 0.1 - 1.5,
                ]))
                .with(Velocity::metres_per_second(1., 0., 0.).unwrap())
                .with(shape)
        };
        sim.spawn(
            Key(i),
            if paint && i % 3 == 1 {
                entity.with(Colour(i as u32))
            } else {
                entity
            },
        )
        .unwrap();
    }
}

fn replay(workers: usize, reversed: bool) -> Vec<u64> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .unwrap()
        .install(|| {
            let mut all = server();
            let mut left = server();
            let mut right = server();
            let mut plain = server();
            populate(&mut all, None, reversed, true);
            populate(&mut plain, None, !reversed, false);
            populate(&mut left, Some(0), !reversed, true);
            populate(&mut right, Some(1), reversed, true);
            left.set_ghosts(&[right.record(Key(1)).unwrap()]).unwrap();
            right.set_ghosts(&[left.record(Key(0)).unwrap()]).unwrap();
            let mut hashes = Vec::new();
            let checkpoint = all.save();
            for tick in 0..210 {
                if tick == 75 {
                    right.insert(&left.take(Key(4)).unwrap()).unwrap();
                }
                let mut cmd = TickInputs::new();
                if tick == 120 {
                    cmd.set(Key(4), Velocity::metres_per_second(0., 3., 0.).unwrap());
                }
                for s in [&mut all, &mut left, &mut right, &mut plain] {
                    s.tick(&cmd).unwrap();
                }
                let hash = all.state_hash();
                assert_eq!(
                    hash,
                    left.state_hash().wrapping_add(right.state_hash()),
                    "tick {tick}"
                );
                hashes.push(hash);
                for key in (2..258).map(Key) {
                    assert_eq!(all.get::<Body>(key), plain.get::<Body>(key));
                    assert_eq!(all.get::<Position>(key), plain.get::<Position>(key));
                    assert_eq!(all.get::<Velocity>(key), plain.get::<Velocity>(key));
                }
            }
            all.restore(&checkpoint).unwrap();
            for (tick, &hash) in hashes.iter().enumerate() {
                let mut cmd = TickInputs::new();
                if tick == 120 {
                    cmd.set(Key(4), Velocity::metres_per_second(0., 3., 0.).unwrap());
                }
                all.tick(&cmd).unwrap();
                assert_eq!(all.state_hash(), hash);
            }
            hashes
        })
}

#[test]
fn same_bits_after_handoff_restore_and_layout_changes() {
    assert_eq!(replay(1, false), replay(8, true));
}

#[test]
fn sleeping_sphere_wakes_when_support_is_replaced_at_same_row() {
    let mut s = server();
    s.spawn(Key(0), EntityBuilder::new().with(floor(0., 0.)))
        .unwrap();
    s.spawn(
        PLAYER,
        EntityBuilder::new()
            .with(at([0., 1., 0.]))
            .with(Velocity::default())
            .with(Body::sphere(0.25).unwrap()),
    )
    .unwrap();
    for _ in 0..80 {
        s.tick(&TickInputs::new()).unwrap();
    }
    assert!(s.get::<Body>(PLAYER).unwrap().asleep());
    s.despawn(Key(0)).unwrap();
    s.spawn(Key(1), EntityBuilder::new().with(floor(0., -1.)))
        .unwrap();
    s.tick(&TickInputs::new()).unwrap();
    assert_eq!(s.get::<Position>(PLAYER).unwrap().y, 25000 - 251);
    assert!(!s.get::<Body>(PLAYER).unwrap().asleep());
    for _ in 0..80 {
        s.tick(&TickInputs::new()).unwrap();
    }
    assert_eq!(
        s.get::<Body>(PLAYER).unwrap().ground().unwrap().body,
        1
    );
}

#[test]
fn crossing_a_join_on_a_tilted_floor() {
    // Two tiles on the same 3:4 slope, with their seam across the grade.
    let mut g = Game::new();
    for sign in [-1., 1.] {
        g.spawn_box(
            Key(if sign < 0. { 1 } else { 2 }),
            block([sign * 2., sign * 1.5, 0.], [5., 0.2, 4.])
                .rotated([0., 0., 0.75_f64.atan().to_degrees()])
                .unwrap(),
        )
        .unwrap();
    }
    body(&mut g, [-1., 1., 0.], capsule());
    ticks(&mut g, 60);
    go(&mut g, 2.5, 0., 0.);
    for i in 1..=50 {
        ticks(&mut g, 1);
        assert_eq!(pos(&g).x, -100000 + 4000 * i, "tick {i}");
        assert!(g.ground(PLAYER).is_some(), "tick {i} {:?}", pos(&g));
    }
}

#[test]
fn both_shapes_hit_a_thin_oblique_box_from_either_side() {
    for b in [
        Body::sphere(0.02).unwrap(),
        Body::capsule(0.02, 0.12).unwrap(),
    ] {
        for sign in [-1., 1.] {
            let mut g = Game::new();
            // Yaw about Y aligns the wall normal with (1,0,1).
            g.spawn_box(
                Key(1),
                block([0.; 3], [5., 5., 0.01])
                    .rotated([0., 45., 0.])
                    .unwrap(),
            )
            .unwrap();
            body(&mut g, [0.08 * sign, 0., 0.08 * sign], b);
            go(&mut g, -14. * sign, 0., -14. * sign);
            ticks(&mut g, 1);
            let p = pos(&g);
            assert!(((p.x + p.z) as f64 * sign / 2f64.sqrt() - 2500.).abs() < 1.);
            assert!(!g.get::<Body>(PLAYER).unwrap().asleep());
            assert_eq!(g.get::<Velocity>(PLAYER).unwrap().y, -251);
        }
    }
}

#[test]
fn a_colour_change_and_a_partial_sleeper_do_not_hide_a_removed_floor() {
    let mut s = server();
    let floor_key = Key(40);
    s.spawn(floor_key, EntityBuilder::new().with(floor(0., 0.)))
        .unwrap();
    for k in 0..40 {
        let p = at([-1. + 0.05 * k as f64, 0.2, 0.]);
        s.spawn(
            Key(k),
            EntityBuilder::new()
                .with(p)
                .with(Body::sphere(0.2).unwrap())
                .with(Velocity::default()),
        )
        .unwrap();
    }
    for _ in 0..45 {
        s.tick(&TickInputs::new()).unwrap();
    }
    for k in 0..20 {
        let record = s.take(Key(k)).unwrap();
        s.spawn(
            Key(k),
            EntityBuilder::new()
                .with(record.get::<Position>().unwrap())
                .with(record.get::<Body>().unwrap())
                .with(Velocity::new(10, 0, 0))
                .with(Colour(4)),
        )
        .unwrap();
    }
    s.tick(&TickInputs::new()).unwrap();
    assert_eq!(
        (0..40)
            .filter(|&i| s.get::<Body>(Key(i)).unwrap().asleep())
            .count(),
        20
    );
    s.despawn(floor_key).unwrap();
    s.tick(&TickInputs::new()).unwrap();
    for i in 0..40 {
        assert_eq!(s.get::<Velocity>(Key(i)).unwrap().y, -251);
        assert!(s.get::<Body>(Key(i)).unwrap().ground().is_none());
    }
}

#[test]
fn diagonal_grade_supports_a_stationary_character() {
    let mut g = Game::new();
    let box_shape = block([0.; 3], [8., 0.24, 8.])
        .rotated([22., 31., -17.])
        .unwrap();
    g.spawn_box(Key(1), box_shape).unwrap();
    body(&mut g, [0., 3., 0.], capsule());
    go(&mut g, 0., -30., 0.);
    ticks(&mut g, 15);
    let p = pos(&g);
    let n = normal(&g);
    assert!(n[0].abs() > 0.05 && n[2].abs() > 0.05);
    assert!((p.y as f64 - 60000. - 42000. / n[1]).abs() < 2.);
    ticks(&mut g, 100);
    assert_eq!(pos(&g), p);
    assert!(g.get::<Body>(PLAYER).unwrap().asleep());
    assert_eq!(g.get::<LevelBox>(Key(1)), Some(box_shape));
}
