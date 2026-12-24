//! The level at the ends of its ranges: the world's edges, the highest
//! speeds, boxes as long as the world, the biggest and smallest bodies.
//! Tests are built with overflow checks, so a sum or product that does not
//! fit fails here.

use latch_core::{
    level::{geometry::Solid, index::Index, motion::Motion, motion::Scene, NORMAL},
    Body, LevelBox, Position, Velocity,
};

/// The farthest whole metre of the world.
const FAR: f64 = 21_474.;
/// The longest whole side a box can have.
const LONG: f64 = 21_474.;
const STILL: Velocity = Velocity { x: 0, y: 0, z: 0 };

fn index(boxes: &[LevelBox]) -> Index {
    Index::new(
        boxes
            .iter()
            .enumerate()
            .map(|(i, &b)| Solid::new(i as u64, b)),
    )
}

fn at(x: f64, y: f64, z: f64) -> Position {
    Position::metres(x, y, z).unwrap()
}

/// Let a body fall or move for some ticks, keeping what the level leaves of
/// its speed.
fn run(index: &Index, start: Position, velocity: Velocity, body: Body, ticks: usize) -> Motion {
    let scene = Scene::new(index);
    let mut m = scene.advance(start, velocity, body);
    for _ in 1..ticks {
        m = scene.advance(m.position, m.velocity, m.body);
    }
    m
}

/// Let a body fall straight down and stand for 200 ticks.
fn stand(index: &Index, start: Position, body: Body) -> Motion {
    let mut m = run(index, start, STILL, body, 1);
    for _ in 1..200 {
        m = run(index, m.position, Velocity::new(0, m.velocity.y, 0), m.body, 1);
    }
    m
}

/// Turned boxes, a slope and a step in a corner of the world do to a walker
/// what they do at its centre, to the last unit.
#[test]
fn the_level_is_alike_everywhere_in_the_world() {
    let walk = |[cx, cy, cz]: [f64; 3]| {
        let boxes = [
            LevelBox::metres([cx, cy - 0.5, cz], [12., 1., 12.]).unwrap(),
            LevelBox::metres([cx + 2., cy, cz], [3., 0.4, 6.])
                .unwrap()
                .rotated([0., 0., 20.])
                .unwrap(),
            LevelBox::metres([cx - 1., cy + 1., cz + 3.], [2., 1., 2.])
                .unwrap()
                .rotated([25., 40., 10.])
                .unwrap(),
            LevelBox::metres([cx - 3., cy + 0.1, cz], [1., 0.2, 6.]).unwrap(),
        ];
        let index = index(&boxes);
        let scene = Scene::new(&index);
        let origin = at(cx, cy, cz);
        let mut path = Vec::new();
        for (dx, dz) in [(3_000, 0), (-3_000, 200), (1_000, 3_000), (-900, -2_700)] {
            let mut m = Motion {
                position: at(cx, cy + 1.5, cz),
                velocity: STILL,
                body: Body::capsule(0.3, 1.8).unwrap(),
            };
            for _ in 0..200 {
                m = scene.advance(m.position, Velocity::new(dx, m.velocity.y, dz), m.body);
                let p = m.position;
                path.push((
                    [p.x - origin.x, p.y - origin.y, p.z - origin.z],
                    m.velocity,
                    m.body,
                ));
            }
        }
        path
    };
    let middle = walk([0.; 3]);
    for corner in [[FAR - 7.; 3], [7. - FAR; 3], [FAR - 7., 7. - FAR, 0.]] {
        for (tick, (here, there)) in middle.iter().zip(walk(corner)).enumerate() {
            assert_eq!(*here, there, "{corner:?}, tick {tick}");
        }
    }
}

/// The greatest speed there is crosses the whole world in a tick. A wall of a
/// centimetre stops it, from both sides and across a corner of the world.
#[test]
fn the_highest_speed_does_not_pass_a_thin_wall() {
    let wall = index(&[LevelBox::metres([0.; 3], [0.01, LONG, LONG]).unwrap()]);
    for body in [Body::sphere(0.3), Body::capsule(0.3, 1.8)] {
        let body = body.unwrap().with_gravity(0.).unwrap();
        for side in [-1., 1.] {
            let start = at(side * (FAR - 1.), 0., 0.);
            let speed = if side < 0. { i32::MAX } else { -i32::MAX };
            let m = run(&wall, start, Velocity::new(speed, 0, 0), body, 1);
            assert!(
                (m.position.x - (side * 30_500.) as i32).abs() <= 2,
                "{side}: {:?}",
                m.position
            );
            assert_eq!(m.velocity.x, 0);
            assert_eq!(m.hit().unwrap().normal, [side as i32 * NORMAL, 0, 0]);
            // Slides along the wall as well as into it, on all axes.
            let start = at(side * 10., 0., 0.);
            let m = run(
                &wall,
                start,
                Velocity::new(speed, i32::MAX, i32::MAX),
                body,
                1,
            );
            assert!(
                (m.position.x - (side * 30_500.) as i32).abs() <= 2,
                "{side}: {:?}",
                m.position
            );
        }
    }
}

/// With nothing in the way the edge of the world stops a body.
#[test]
fn the_edge_of_the_world_holds() {
    let empty = index(&[]);
    let body = Body::capsule(0.3, 1.8)
        .unwrap()
        .with_gravity(-1.0e6)
        .unwrap();
    for speed in [i32::MIN, i32::MAX] {
        let m = run(
            &empty,
            at(0., 0., 0.),
            Velocity::new(speed, speed, speed),
            body,
            5,
        );
        let edge = if speed < 0 { i32::MIN } else { i32::MAX };
        assert!(
            (i64::from(m.position.x) - i64::from(edge)).abs() <= 1,
            "{:?}",
            m.position
        );
        assert!(
            (i64::from(m.position.z) - i64::from(edge)).abs() <= 1,
            "{:?}",
            m.position
        );
    }
}

/// A ramp as long as the world: at its far ends a walker still stands on the
/// surface. Its stored angle is good to a billionth, 0.02 mm at 10 km.
#[test]
fn a_ramp_across_the_world_is_flat_to_a_few_units() {
    for degrees in [1_f64, 20., 44.] {
        let ramp = LevelBox::metres([0.; 3], [LONG, 2., 50.])
            .unwrap()
            .rotated([0., 0., degrees])
            .unwrap();
        let index = index(&[ramp]);
        let (sin, cos) = degrees.to_radians().sin_cos();
        for along in [-10_700_f64, -300., 0., 5_000., 10_700.] {
            // Under the ball's centre, seen square to the ramp.
            let above = |up: f64| at(along * cos - up * sin, along * sin + up * cos, 0.);
            let body = Body::sphere(0.3).unwrap();
            let m = stand(&index, above(1.31), body);
            let expected = above(1.3);
            let slid = f64::from(m.position.x) - f64::from(expected.x);
            let off = f64::from(m.position.y) - f64::from(expected.y) - slid * sin / cos;
            assert!(
                off.abs() <= 8.,
                "{degrees}, {along} m: {off} units off the surface"
            );
            let normal = m.ground().unwrap().normal;
            assert!(
                (f64::from(normal[1]) - cos * f64::from(NORMAL)).abs() <= 4.,
                "{degrees}, {along} m: {normal:?}"
            );
        }
    }
}

/// A body as small as a unit and one as big as half the world rest on the
/// same floor. So does a capsule as high as the world.
#[test]
fn the_smallest_and_the_biggest_body_rest() {
    let floor = index(&[LevelBox::metres([0., -0.5, 0.], [100., 1., 100.]).unwrap()]);
    for (radius, height) in [
        (0.00001, 0.),
        (0.00001, 1.8),
        (0.3, 1.8),
        (10_000., 0.),
        (0.3, 20_000.),
        (4_000., 20_000.),
    ] {
        let body = if height > 0. {
            Body::capsule(radius, height)
        } else {
            Body::sphere(radius)
        }
        .unwrap();
        let rest = f64::max(radius, height / 2.);
        let m = run(&floor, at(0., rest + 0.01, 0.), STILL, body, 100);
        assert_eq!(
            m.position,
            at(0., rest, 0.),
            "radius {radius}, height {height}"
        );
        assert_eq!(m.ground().unwrap().normal, [0, NORMAL, 0]);
        assert!(m.body.asleep());
    }
}

/// Slopes on both sides of a walker's limit, up to a hair from upright.
#[test]
fn slope_limits_hold_up_to_the_vertical() {
    for limit in [0.1, 45., 60., 89., 89.9] {
        for (degrees, stands) in [(limit - 0.0005, true), (limit + 0.0005, false)] {
            let ramp = LevelBox::metres([0.; 3], [40., 2., 40.])
                .unwrap()
                .rotated([0., 0., degrees])
                .unwrap();
            let index = index(&[ramp]);
            let (sin, cos) = degrees.to_radians().sin_cos();
            let body = Body::sphere(0.3).unwrap().with_slope_limit(limit).unwrap();
            let m = run(&index, at(-1.3001 * sin, 1.3001 * cos, 0.), STILL, body, 30);
            assert_eq!(
                m.ground().is_some(),
                stands,
                "limit {limit}, slope {degrees}: {m:?}"
            );
        }
    }
}
