//! Run with --nocapture for each flight's travel, largest vertical displacement
//! (position units), ticks without walkable ground and worst horizontal error.
use latch_core::{
    glam::DVec3,
    level::geometry::Bounds,
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, LevelBox, Position, Velocity,
};

fn slab(left: f64, right: f64, bottom: f64, top: f64) -> LevelBox {
    LevelBox::meters(
        [(left + right) / 2., (bottom + top) / 2., 0.],
        [right - left, top - bottom, 40.],
    )
    .unwrap()
}
fn level(boxes: Vec<LevelBox>) -> Index {
    Index::new(
        boxes
            .into_iter()
            .enumerate()
            .map(|(i, b)| Solid::new(i as u64, b)),
    )
}
#[derive(Debug)]
struct Walk {
    passed: bool,
    arrived: bool,
    worst_error: i32,
    kept: f64,
    jump: i32,
    air: i32,
    longest: i32,
    unsupported: i32,
    ticks: i32,
}
fn walk(
    index: &Index,
    rise: f64,
    length: f64,
    radius: f64,
    speed: f64,
    angle: f64,
    down: bool,
) -> Walk {
    let scene = Scene::new(index);
    let mut b = Body::capsule(radius, 1.8).unwrap();
    let direction = if down { -1. } else { 1. };
    let (start, end) = if down {
        (length + 0.65, -0.65)
    } else {
        (-0.65, length + 0.65)
    };
    let mut p = Position::meters(start, 0.9 + if down { rise } else { 0. }, 0.).unwrap();
    let mut v = Velocity::meters_per_second(
        direction * speed * angle.to_radians().cos(),
        0.,
        speed * angle.to_radians().sin(),
    )
    .unwrap();
    let initial = p;
    let mut worst_error = 0;
    let mut jump = 0;
    let mut air = 0;
    let mut streak = 0;
    let mut longest = 0;
    let mut unsupported = 0;
    let mut ticks = 0;
    let target = (end * 100000.).round() as i32;
    let mut reached = false;
    for _ in 0..2 * (target - initial.x).abs() / v.x.abs() + 40 {
        let m = scene.advance(p, v, b);
        worst_error = worst_error
            .max((m.position.x - p.x - v.x).abs())
            .max((m.position.z - p.z - v.z).abs());
        let center = DVec3::new(
            m.position.x as f64,
            m.position.y as f64,
            m.position.z as f64,
        );
        let half = 90000. - radius * 100000.;
        let reach = DVec3::new(radius * 100000., 90000., radius * 100000.);
        index.visit(
            Bounds {
                lo: center - reach,
                hi: center + reach,
            },
            |solid| {
                let gap = solid.contact(center, half, radius * 100000.).gap;
                assert!(gap >= -1., "penetration at {center:?}: {gap}");
            },
        );
        jump = jump.max((m.position.y - p.y).abs());
        ticks += 1;
        air += i32::from(m.ground().is_none());
        streak = if m.ground().is_none() { streak + 1 } else { 0 };
        longest = longest.max(streak);
        unsupported += i32::from(!m.body.is_supported());
        p = m.position;
        b = m.body;
        v.y = m.velocity.y;
        if (p.x - target) * v.x.signum() >= 0 {
            reached = true;
            break;
        }
    }
    let kept = ((p.x - initial.x) as f64 * v.x as f64 + (p.z - initial.z) as f64 * v.z as f64)
        / ((v.x.pow(2) + v.z.pow(2)) as f64 * ticks as f64);
    let arrived = reached && b.ground().is_some();
    for _ in 0..40 {
        let m = scene.advance(p, Velocity::new(0, v.y, 0), b);
        p = m.position;
        b = m.body;
        v.y = m.velocity.y;
    }
    let passed = reached
        && p.y
            == 90000
                + if down {
                    0
                } else {
                    (rise * 100000.).round() as i32
                }
        && b.asleep();
    Walk {
        passed,
        arrived,
        worst_error,
        kept,
        jump,
        air,
        longest,
        unsupported,
        ticks,
    }
}
#[test]
fn ten_steps_keep_the_requested_horizontal_motion() {
    let mut failures = 0;
    let mut count = 0;
    for rise in [0.10, 0.15, 0.20, 0.25, 0.30] {
        for tread in [0.20, 0.25, 0.28, 0.35, 0.50] {
            for style in ["solid", "open"] {
                let mut boxes = vec![slab(-4., 0., -0.1, 0.)];
                for i in 0..10 {
                    let top = (i + 1) as f64 * rise;
                    boxes.push(slab(
                        i as f64 * tread,
                        (i + 1) as f64 * tread,
                        if style == "open" { top - 0.04 } else { 0. },
                        top,
                    ));
                }
                boxes.push(slab(
                    10. * tread,
                    10. * tread + 4.,
                    10. * rise - 0.04,
                    10. * rise,
                ));
                let index = level(boxes);
                for r in [0.25, 0.30, 0.40] {
                    for speed in [1.5, 3., 6.] {
                        for angle in [0., 30.] {
                            for down in [false, true] {
                                let w =
                                    walk(&index, 10. * rise, 10. * tread, r, speed, angle, down);
                                println!("flight {rise} {tread} {style} {r} {speed} {angle} {down} {} {:.6} {} {} {} {} {} {} {}",w.passed,w.kept,w.jump,w.air,w.ticks,w.arrived,w.worst_error,w.longest,w.unsupported);
                                failures += usize::from(
                                    !w.passed
                                        || !w.arrived
                                        || w.worst_error != 0
                                        || w.unsupported != 0,
                                );
                                count += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(failures, 0, "of {count}");
}
#[test]
fn separate_parts() {
    let mut failures = 0;
    for style in ["curb", "split", "riser"] {
        for angle in [0_f64, 30.] {
            let mut boxes = vec![slab(-4., 0., -0.1, 0.)];
            match style {
                "curb" => boxes.extend([slab(0., 0.02, 0., 0.2), slab(0.02, 4., 0., 0.19)]),
                "split" => {
                    let seam = 0.45 * angle.to_radians().tan();
                    for z in [seam - 5., seam + 5.] {
                        boxes.push(LevelBox::meters([2., 0.1, z], [4., 0.2, 10.]).unwrap());
                    }
                }
                _ => boxes.extend([slab(0., 0.01, 0., 0.2), slab(0.01, 4., 0.18, 0.2)]),
            }
            let h = if style == "curb" { 0.19 } else { 0.2 };
            let w = walk(&level(boxes), h, 0.5, 0.3, 3., angle, false);
            println!("parts {style} {angle} {w:?}");
            failures +=
                usize::from(!w.passed || !w.arrived || w.worst_error != 0 || w.unsupported != 0);
        }
    }
    assert_eq!(failures, 0);
}

fn assert_blocked(obstacles: Vec<LevelBox>, radius: f64, limit: f64, speed: f64) {
    let index = level(obstacles);
    let scene = Scene::new(&index);
    let mut p = Position::meters(-0.7, 0.9, 0.).unwrap();
    let mut body = Body::capsule(radius, 1.8)
        .unwrap()
        .with_step_height(limit)
        .unwrap();
    let mut desired = Velocity::meters_per_second(speed, 0., 0.).unwrap();
    for tick in 0..160 {
        let m = scene.advance(p, desired, body);
        p = m.position;
        body = m.body;
        desired.y = m.velocity.y;
        assert!(
            p.x < 0 && p.y == 90000,
            "tick {tick} {radius} {limit} {speed} {p:?}"
        );
    }
}

#[test]
fn high_risers_walls_and_low_ceilings_block_repeated_attempts() {
    for radius in [0.25, 0.30, 0.40] {
        for speed in [1.5, 3., 6.] {
            let floor = slab(-4., 0., -0.1, 0.);
            for (height, limit) in [
                (0.31, 0.30),
                (0.30001, 0.30),
                (3., 0.30),
                (0.10, 0.05),
                (0.05001, 0.05),
            ] {
                assert_blocked(vec![floor, slab(0., 4., 0., height)], radius, limit, speed);
            }
            assert_blocked(
                vec![floor, slab(0., 4., 0., 0.2), slab(-2., 4., 1.98, 2.1)],
                radius,
                0.30,
                speed,
            );
        }
    }
}

#[test]
fn repeated_small_moves_cannot_walk_up_a_steep_ramp() {
    for angle in [46_f64, 60., 80.] {
        let a = angle.to_radians();
        let ramp = LevelBox::meters(
            [
                2. * a.cos() + 0.05 * a.sin(),
                2. * a.sin() - 0.05 * a.cos(),
                0.,
            ],
            [4., 0.1, 4.],
        )
        .unwrap()
        .rotated([0., 0., angle])
        .unwrap();
        for speed in [0.5, 1.5, 6.] {
            assert_blocked(vec![slab(-4., 0., -0.1, 0.), ramp], 0.3, 0.3, speed);
        }
    }
}

#[test]
fn a_cliff_does_not_pull_the_capsule_down_like_a_lower_tread() {
    let index = level(vec![slab(-2., 0., -0.1, 0.)]);
    let scene = Scene::new(&index);
    let p = Position::meters(0.20, 0.6 + (0.3_f64.powi(2) - 0.2_f64.powi(2)).sqrt(), 0.).unwrap();
    let v = Velocity::new(5000, 0, 0);
    let body = Body::capsule(0.3, 1.8).unwrap();
    let edge = scene.advance(p, v, body);
    let free = scene.advance(p, v, body.with_step_height(0.).unwrap());
    assert_eq!(edge.position, free.position);
    assert!(edge.ground().is_none());
    let next = scene.advance(edge.position, v, edge.body);
    assert_eq!(next.velocity.y, -251);
}
