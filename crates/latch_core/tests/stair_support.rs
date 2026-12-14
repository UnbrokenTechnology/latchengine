use latch_core::{
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, Game, Key, LevelBox, Position, Velocity,
};

fn slab(lo: f64, hi: f64, y: f64) -> LevelBox {
    LevelBox::metres([(lo + hi) * 0.5, y - 0.02, 0.], [hi - lo, 0.04, 4.]).unwrap()
}
fn capsule() -> Body {
    Body::capsule(0.30, 1.8).unwrap()
}
fn supported(body: Body) -> bool {
    body.ground().is_some()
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
                let mut p = Position::metres(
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
                count += 1;
                missing += usize::from(!supported(body));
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
                        usize::from(at != p || !supported(b) || (idle >= 30 && !b.asleep()));
                    for (dx, dz) in [(2400, 0), (-2400, 0), (0, 2400), (0, -2400)] {
                        let m = scene.advance(at, Velocity::new(dx, 0, dz), b);
                        bad_resume += usize::from(
                            m.position.x != p.x + dx
                                || m.position.z != p.z + dz
                                || !supported(m.body),
                        );
                    }
                    let jump = scene.advance(at, Velocity::new(0, 5000, 0), b);
                    assert!(!supported(jump.body) && jump.velocity.y == 4749);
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
    g.spawn_body(k, Position::metres(-0.31, 0.9, 0.).unwrap(), capsule())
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
                LevelBox::metres([0.28, -0.15, 0.], [0.01, 0.1, 3.]).unwrap(),
            ],
            false,
        ),
        (
            "side",
            vec![LevelBox::metres([1., -0.22, 0.6], [2., 0.04, 1.]).unwrap()],
            false,
        ),
        ("missing", vec![slab(0.28, 3., -0.2)], false),
        ("rail", vec![slab(0.24, 0.26, -0.2)], false),
    ] {
        let mut boxes = vec![slab(-2., 0., 0.)];
        boxes.extend(lower);
        let world = index(boxes);
        let scene = Scene::new(&world);
        let p = Position::metres(0.20, 0.6 + 0.05_f64.sqrt(), 0.).unwrap();
        let v = Velocity::new(5000, 0, 0);
        let edge = scene.advance(p, v, capsule());
        let free = scene.advance(p, v, capsule().with_step_height(0.).unwrap());
        println!(
            "{name} y {} free {} support {}",
            edge.position.y,
            free.position.y,
            supported(edge.body)
        );
        failures += usize::from(
            supported(edge.body) != expected || (!expected && edge.position != free.position),
        );
    }
    assert_eq!(failures, 0);
}
