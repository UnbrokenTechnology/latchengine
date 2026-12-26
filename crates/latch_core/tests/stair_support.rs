use latch_core::{
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, Game, Key, LevelBox, Position, Velocity,
};

fn slab(lo: f64, hi: f64, y: f64) -> LevelBox {
    LevelBox::meters([(lo + hi) * 0.5, y - 0.02, 0.], [hi - lo, 0.04, 4.]).unwrap()
}
fn capsule() -> Body {
    Body::capsule(0.30, 1.8).unwrap()
}
fn index(shapes: Vec<LevelBox>) -> Index {
    Index::new(
        shapes
            .into_iter()
            .enumerate()
            .map(|(i, s)| Solid::new(i as u64, s)),
    )
}
#[test]
fn stop_turn_and_restore() {
    let world = index(vec![slab(-3., 0., 0.), slab(0., 3., 0.2)]);
    let scene = Scene::new(&world);
    let mut failures = [0; 4];
    let mut missing = 0;
    let mut bad_resume = 0;
    let mut drift = [0; 4];
    let mut count = 0;
    // Sweep both ways across the transition. Include one unit either side
    // of the first touch and the 45-degree contact change.
    for direction in [1, -1] {
        for x in (-31000..=1000).step_by(500).chain([-28284, -21213, 0]) {
            for offset in [-1, 0, 1] {
                let mut p = Position::meters(
                    if direction == 1 { -0.4 } else { 0.1 },
                    if direction == 1 { 0.9 } else { 1.1 },
                    0.,
                )
                .unwrap();
                let mut body = capsule();
                for _ in 0..30 {
                    if p.x == x + offset {
                        break;
                    }
                    let m = scene.advance(
                        p,
                        Velocity::new((x + offset - p.x).clamp(-2000, 2000), 0, 0),
                        body,
                    );
                    assert_ne!(p.x, m.position.x);
                    p = m.position;
                    body = m.body;
                }
                assert_eq!(p.x, x + offset);
                // Load a real ECS snapshot into an independent game for
                // each phase before applying the four idle durations.
                let mut original = Game::new();
                let k = Key(2);
                original.spawn_box(Key(0), slab(-3., 0., 0.)).unwrap();
                original.spawn_box(Key(1), slab(0., 3., 0.2)).unwrap();
                original.spawn_body(k, p, body).unwrap();
                let mut restored = Game::new();
                restored.restore(&original.simulation().save()).unwrap();
                let body = restored.get::<Body>(k).unwrap();
                assert_eq!(restored.get::<Position>(k), Some(p));
                count += 1;
                missing += usize::from(!body.is_supported());
                for (i, idle) in [1, 2, 30, 120].into_iter().enumerate() {
                    let (mut at, mut b, mut v) = (p, body, Velocity::default());
                    for _ in 0..idle {
                        let m = scene.advance(at, v, b);
                        at = m.position;
                        b = m.body;
                        v = m.velocity;
                    }
                    drift[i] += usize::from(at != p);
                    failures[i] +=
                        usize::from(at != p || !b.is_supported() || (idle >= 30 && !b.asleep()));
                    for (dx, dz) in [(2400, 0), (-2400, 0), (0, 2400), (0, -2400)] {
                        let m = scene.advance(at, Velocity::new(dx, 0, dz), b);
                        bad_resume += usize::from(
                            m.position.x != p.x + dx
                                || m.position.z != p.z + dz
                                || !m.body.is_supported(),
                        );
                    }
                    let jump = scene.advance(at, Velocity::new(0, 5000, 0), b);
                    assert!(!jump.body.is_supported() && jump.velocity.y == 4749);
                    let forward = scene.advance(at, Velocity::new(9600, 6000, 0), b);
                    assert!(!forward.body.is_supported());
                    assert_eq!(forward.velocity.y, 5749);
                    assert_eq!(forward.position.y - at.y, 5749);
                }
            }
        }
    }
    println!(
        "phases {count} missing {missing} idle {failures:?} drift {drift:?} resume {bad_resume}"
    );
    assert_eq!((missing, failures, bad_resume), (0, [0; 4], 0));
}
#[test]
fn restore_on_edge() {
    let mut g = Game::new();
    g.spawn_box(Key(0), slab(0., 3., 0.2)).unwrap();
    g.spawn_box(Key(1), slab(-3., 0., 0.)).unwrap();
    let k = Key(2);
    g.spawn_body(k, Position::meters(-0.31, 0.9, 0.).unwrap(), capsule())
        .unwrap();
    g.input(k, Velocity::new(5000, 0, 0));
    g.step().unwrap();
    let snap = g.simulation().save();
    let p = g.get::<Position>(k).unwrap();
    for _ in 0..2 {
        g.restore(&snap).unwrap();
        g.input(k, Velocity::default());
        for _ in 0..120 {
            g.step().unwrap();
        }
        assert_eq!(p, g.get::<Position>(k).unwrap());
        assert!(g.get::<Body>(k).unwrap().asleep());
    }
}
#[test]
fn lower_tread_must_be_reachable() {
    let mut failures = 0;
    for (name, lower, expected) in [
        ("29", vec![slab(0., 3., -0.29)], true),
        ("30", vec![slab(0., 3., -0.30)], true),
        ("31", vec![slab(0., 3., -0.31)], false),
        ("60", vec![slab(0., 3., -0.60)], false),
        ("cliff", vec![], false),
        (
            "glass",
            vec![
                slab(0.29, 3., -0.2),
                LevelBox::meters([0.28, -0.15, 0.], [0.01, 0.1, 3.]).unwrap(),
            ],
            false,
        ),
        (
            "side",
            vec![LevelBox::meters([1., -0.22, 0.6], [2., 0.04, 1.]).unwrap()],
            false,
        ),
        ("missing", vec![slab(0.28, 3., -0.2)], false),
        ("rail", vec![slab(0.24, 0.26, -0.2)], false),
    ] {
        let mut boxes = vec![slab(-2., 0., 0.)];
        boxes.extend(lower);
        let world = index(boxes);
        let scene = Scene::new(&world);
        let p = Position::meters(0.20, 0.6 + 0.05_f64.sqrt(), 0.).unwrap();
        let v = Velocity::new(5000, 0, 0);
        let edge = scene.advance(p, v, capsule());
        let free = scene.advance(p, v, capsule().with_step_height(0.).unwrap());
        println!(
            "{name} y {} free {} support {}",
            edge.position.y,
            free.position.y,
            edge.body.is_supported()
        );
        failures += usize::from(
            edge.body.is_supported() != expected || (!expected && edge.position != free.position),
        );
    }
    assert_eq!(failures, 0);
}

#[test]
fn removed_or_replaced_support_wakes_the_character_even_across_copies() {
    let lower = slab(-2., 0., 0.);
    let upper = slab(0., 2., 0.2);
    let owned = Index::new([Solid::new(0, upper)]);
    let copies = Index::new([Solid::new(1, lower)]);
    let all = Index::new([Solid::new(1, lower), Solid::new(0, upper)]);
    let mut p = Position::meters(-0.31, 0.9, 0.).unwrap();
    let mut b = capsule();
    for i in 0..80 {
        let cmd = Velocity::new(if i == 0 { 5000 } else { 0 }, 0, 0);
        let expected = Scene::new(&all).advance(p, cmd, b);
        for (local, remote) in [(&owned, &copies), (&copies, &owned)] {
            assert_eq!(
                Scene::new(local).with_copies(remote).advance(p, cmd, b),
                expected
            );
        }
        p = expected.position;
        b = expected.body;
    }
    assert!(b.asleep() && b.is_supported() && b.ground().is_none());
    assert_eq!(b.tread(), Some(0));
    for changed in [
        Index::default(),
        Index::new([Solid::new(1, slab(-2., 0., -0.2))]),
    ] {
        let after = Scene::new(&owned)
            .with_copies(&changed)
            .advance(p, Velocity::default(), b);
        assert!(!after.body.asleep() && !after.body.is_supported());
    }
    let after = Scene::new(&copies).advance(p, Velocity::default(), b);
    assert!(!after.body.is_supported() && after.velocity.y < 0);
}

#[test]
fn rail_over_a_void_is_a_collision_without_walking_support() {
    let world = index(vec![slab(-0.01, 0.01, 0.)]);
    let m = Scene::new(&world).advance(
        Position::meters(0., 0.9, 0.).unwrap(),
        Velocity::default(),
        capsule(),
    );
    assert!(m.ground().is_some());
    assert!(!m.body.is_supported());
}

#[test]
fn stop_on_every_tick_of_the_steep_open_flight() {
    let mut boxes = vec![slab(-3., 0., 0.)];
    for i in 0..10 {
        let x = i as f64 * 0.2;
        boxes.push(slab(x, x + 0.2, (i + 1) as f64 * 0.30));
    }
    boxes.push(slab(2., 4., 3.));
    let world = index(boxes);
    let scene = Scene::new(&world);
    for direction in [1, -1] {
        let mut p = Position::meters(
            if direction == 1 { -0.65 } else { 2.65 },
            if direction == 1 { 0.9 } else { 3.9 },
            0.,
        )
        .unwrap();
        let mut b = Body::capsule(0.4, 1.8).unwrap();
        for _ in 0..159 {
            let v = Velocity::new(direction * 2078, 0, 0);
            let m = scene.advance(p, v, b);
            assert!(m.body.is_supported());
            p = m.position;
            b = m.body;
            let mut idle = b;
            for _ in 0..120 {
                let rest = scene.advance(p, Velocity::default(), idle);
                assert_eq!(rest.position, p);
                assert!(rest.body.is_supported());
                idle = rest.body;
            }
            assert!(idle.asleep());
            for cmd in [v, Velocity::new(-v.x, 0, 0), Velocity::new(0, 0, 2000)] {
                let r = scene.advance(p, cmd, idle);
                assert_eq!((r.position.x, r.position.z), (p.x + cmd.x, p.z + cmd.z));
                assert!(r.body.is_supported());
            }
        }
    }
}
