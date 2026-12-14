//! Reproducible measurements. Run with --ignored --nocapture --test-threads 1.
use latch_core::{
    glam::DVec3 as V,
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, LevelBox, Position, Velocity,
};
use rayon::prelude::*;
use std::{io::Write, time::Instant};
fn support(b: Body) -> Option<u64> {
    b.tread()
}
const SCALE: f64 = 100000.;
fn slab(a: f64, b: f64, y: f64, z: f64, w: f64) -> LevelBox {
    LevelBox::metres([(a + b) * 0.5, y - 0.02, z], [b - a, 0.04, w]).unwrap()
}
fn ramp(start: f64, end: f64, y: f64, h: f64, z: f64, width: f64) -> LevelBox {
    let angle = h.atan2(end - start);
    LevelBox::metres(
        [
            (start + end) / 2. + 0.02 * angle.sin(),
            y + h / 2. - 0.02 * angle.cos(),
            z,
        ],
        [(end - start).hypot(h), 0.04, width],
    )
    .unwrap()
    .rotated([0., 0., angle.to_degrees()])
    .unwrap()
}
struct Course {
    boxes: Vec<LevelBox>,
    route: Vec<[f64; 2]>,
    height: f64,
}
fn course(name: &str, hidden: bool) -> Course {
    let (rise, depth) = match name {
        "17-28" => (0.17, 0.28),
        "18-25" => (0.18, 0.25),
        "21-24" => (0.21, 0.24),
        _ => (0.20, 0.25),
    };
    let mut boxes = Vec::new();
    let mut route = vec![[-0.65, 0.]];
    let mut height = rise * 10.;
    match name {
        "kerb" | "ledge" | "high" => {
            height = match name {
                "kerb" => 0.19,
                "high" => 0.3,
                _ => 0.15,
            };
            boxes.push(slab(-4., 0., 0., 0., 8.));
            if hidden {
                boxes.push(ramp(-0.32, 0., 0., height, 0., 8.));
            } else if name == "kerb" {
                boxes.push(slab(0., 0.02, 0.2, 0., 8.));
            }
            boxes.push(slab(
                if !hidden && name == "kerb" { 0.02 } else { 0. },
                4.,
                height,
                0.,
                8.,
            ));
            route.push([0.8, 0.]);
        }
        "spiral" => {
            // 10 radial, overlapping rectangular treads around a two metre radius.
            let r = 2.;
            let a = depth / r;
            route.clear();
            for i in -5..=14 {
                let t = (i as f64 + 0.5) * a;
                let y = rise * ((i + 1) as f64).clamp(0., 10.);
                let tilted = hidden && (-1..9).contains(&i);
                let pitch = if tilted { rise.atan2(depth) } else { 0. };
                // Place the upper face through the leading edges of the
                // overlapping treads. Rotate about the radial axis.
                let offset = if tilted {
                    (depth - 0.36) / 2. + 0.02 * pitch.sin()
                } else {
                    0.
                };
                let orientation = latch_core::glam::DQuat::from_rotation_y(-t)
                    * latch_core::glam::DQuat::from_rotation_z(pitch);
                let (z, yaw, x) = orientation.to_euler(latch_core::glam::EulerRot::ZYX);
                boxes.push(
                    LevelBox::metres(
                        [
                            r * t.sin() + offset * t.cos(),
                            y - 0.02 * pitch.cos() + if tilted { rise / 2. } else { 0. },
                            r * (1. - t.cos()) + offset * t.sin(),
                        ],
                        [
                            if tilted {
                                rise.hypot(depth) + 0.02
                            } else {
                                0.36
                            },
                            0.04,
                            1.2,
                        ],
                    )
                    .unwrap()
                    .rotated([x.to_degrees(), yaw.to_degrees(), z.to_degrees()])
                    .unwrap(),
                );
                if (-3..=12).contains(&i) {
                    route.push([r * t.sin(), r * (1. - t.cos())]);
                }
            }
        }
        "switchback" => {
            boxes.push(slab(-4., 0., 0., 0., 1.4));
            if hidden {
                boxes.push(ramp(-depth, 4. * depth, 0., 1., 0., 1.4));
                boxes.push(ramp(depth, 6. * depth, 2., -1., 2., 1.4));
            } else {
                for i in 0..5 {
                    let x = i as f64 * depth;
                    boxes.push(slab(x, x + depth, (i + 1) as f64 * rise, 0., 1.4));
                    boxes.push(slab(x, x + depth, (10 - i) as f64 * rise, 2., 1.4));
                }
            }
            boxes.push(slab(
                if hidden { 4. * depth } else { 5. * depth },
                3.,
                1.,
                1.,
                3.4,
            ));
            boxes.push(slab(-4., if hidden { depth } else { 0. }, 2., 2., 1.4));
            route.extend([[2., 0.], [2., 2.], [-0.65, 2.]]);
        }
        _ => {
            let width = if name == "side" { 1.4 } else { 12. };
            boxes.push(slab(-4., 0., 0., 0., width));
            if hidden {
                boxes.push(ramp(-depth, 9. * depth, 0., height, 0., width));
            } else {
                for i in 0..10 {
                    if name == "gap" && i == 4 {
                        continue;
                    }
                    let x = i as f64 * depth;
                    boxes.push(slab(x, x + depth, rise * (i + 1) as f64, 0., width));
                }
            }
            boxes.push(slab(
                if hidden { 9. * depth } else { 10. * depth },
                10. * depth + 4.,
                height,
                0.,
                width,
            ));
            route.push([10. * depth + 0.65, 0.]);
        }
    }
    Course {
        boxes,
        route,
        height,
    }
}
fn index(boxes: &[LevelBox]) -> Index {
    Index::new(
        boxes
            .iter()
            .enumerate()
            .map(|(i, b)| Solid::new(i as u64, *b)),
    )
}
fn route(c: &Course, mode: &str, speed: f64) -> (Position, Vec<Velocity>) {
    let mut points = c.route.clone();
    if mode == "down" {
        points.reverse();
    }
    if mode == "diagonal" {
        points[1][1] = (points[1][0] - points[0][0]) * 30_f64.to_radians().tan();
    }
    if ["stop", "turn", "jump", "side"].contains(&mode) {
        points.insert(1, [1. - 0.26, 0.]);
        if mode == "turn" {
            points[2] = points[0];
        }
        if mode == "side" {
            points[2] = [0.74, 1.6];
        }
    }
    let start = Position::metres(
        points[0][0],
        0.9 + if mode == "down" { c.height } else { 0. },
        points[0][1],
    )
    .unwrap();
    let mut commands = Vec::new();
    for (i, p) in points.windows(2).enumerate() {
        let dx = p[1][0] - p[0][0];
        let dz = p[1][1] - p[0][1];
        let n = (dx.hypot(dz) / (speed * 0.016)).ceil() as i32;
        // Keep the requested speed until the final partial tick of each leg.
        let coord = |d: f64, j: i32| {
            (d * SCALE * (speed * 0.016 * j as f64 / dx.hypot(dz)).min(1.)).round() as i32
        };
        if i == 1 && ["stop", "turn", "jump"].contains(&mode) {
            commands.extend([Velocity::default(); 32]);
        }
        for j in 1..=n {
            let step = |d| coord(d, j) - coord(d, j - 1);
            commands.push(Velocity::new(
                step(dx),
                if i == 1 && j == 1 && mode == "jump" {
                    6000
                } else {
                    0
                },
                step(dz),
            ));
        }
    }
    (start, commands)
}
#[test]
#[ignore = "side by side traces"]
fn traces() {
    let root = std::env::var("STAIR_OUT").unwrap_or_else(|_| "../../target/stair-traces".into());
    std::fs::create_dir_all(&root).unwrap();
    for hidden in [false, true] {
        let tag = if hidden { "ramp" } else { "steps" };
        let mut shapes = std::io::BufWriter::new(
            std::fs::File::create(format!("{root}/{tag}-boxes.txt")).unwrap(),
        );
        let mut file =
            std::io::BufWriter::new(std::fs::File::create(format!("{root}/{tag}.csv")).unwrap());
        writeln!(file,"course,mode,speed,tick,x,y,z,support,tread,raw,vy,dx,dz,jump,clearance,penetration,foot_gap").unwrap();
        for name in [
            "17-28",
            "18-25",
            "20-25",
            "21-24",
            "kerb",
            "ledge",
            "high",
            "spiral",
            "switchback",
            "side",
            "gap",
        ] {
            let c = course(name, hidden);
            for (id, b) in c.boxes.iter().enumerate() {
                writeln!(shapes, "{name} {id} {b:?}").unwrap();
            }
            let real = course(name, false);
            let solids: Vec<_> = real
                .boxes
                .iter()
                .enumerate()
                .map(|(i, b)| Solid::new(i as u64, *b))
                .collect();
            let world = index(&c.boxes);
            let scene = Scene::new(&world);
            let modes: &[&str] = match name {
                "side" => &["side"],
                "gap" => &["up", "down"],
                "spiral" | "switchback" => &["up", "down"],
                "20-25" => &["up", "down", "diagonal", "stop", "turn", "jump"],
                _ => &["up", "down", "diagonal"],
            };
            for &mode in modes {
                for speed in [1.5, 3., 6.] {
                    let (mut p, commands) = route(&c, mode, speed);
                    let mut b = Body::capsule(0.3, 1.8).unwrap();
                    let mut vy = 0;
                    for (tick, mut v) in commands.into_iter().enumerate() {
                        let jump = v.y != 0;
                        if !jump {
                            v.y = vy;
                        }
                        let m = scene.advance(p, v, b);
                        p = m.position;
                        b = m.body;
                        vy = m.velocity.y;
                        let center = V::new(p.x as f64, p.y as f64, p.z as f64);
                        let mut clearance = -1e7_f64;
                        let mut penetration = 0_f64;
                        let mut gap = f64::INFINITY;
                        for solid in &solids {
                            let high = V::new(center.x, 600000., center.z);
                            if let Some((t, _)) = solid.cast(high, -V::Y * 1e6, 60000., 30000.) {
                                clearance = clearance.max(high.y - t * 1e6);
                            }
                            penetration =
                                penetration.max(-solid.contact(center, 60000., 30000.).gap);
                            gap = gap.min(solid.contact(center - 90000. * V::Y, 0., 0.).gap.abs());
                        }
                        let supported = support(b);
                        let raw = b.ground().is_some();
                        let kind = if supported.is_none() {
                            "air"
                        } else if b.path_lift() > 0 {
                            "path"
                        } else if raw {
                            "floor"
                        } else {
                            "edge"
                        };
                        let id = supported.map(|n| n.to_string()).unwrap_or_default();
                        writeln!(file,"{name},{mode},{speed},{tick},{},{},{},{kind},{id},{raw},{vy},{},{},{jump},{clearance:.3},{penetration:.3},{gap:.3}",p.x,p.y,p.z,v.x,v.z).unwrap();
                    }
                }
            }
        }
    }
}
#[test]
#[ignore = "10k active characters"]
fn cost() {
    for hidden in [false, true] {
        let c = course("20-25", hidden);
        let world = index(&c.boxes);
        let scene = Scene::new(&world);
        let (p, cmds) = route(&c, "up", 3.);
        for active in [5, 100] {
            let mut states = vec![(p, Body::capsule(0.3, 1.8).unwrap(), 0); 10000];
            let mut times = Vec::new();
            for tick in 0..208 {
                let start = Instant::now();
                states.par_iter_mut().enumerate().for_each(|(i, s)| {
                    let mut v = cmds[(tick + i) % cmds.len()];
                    if (tick + i) % cmds.len() == 0 {
                        *s = (p, Body::capsule(0.3, 1.8).unwrap(), 0);
                    }
                    if i % 100 >= active {
                        v.x = 0;
                        v.z = 100;
                    }
                    v.y = s.2;
                    let m = scene.advance(s.0, v, s.1);
                    *s = (m.position, m.body, m.velocity.y);
                });
                if tick >= 80 {
                    times.push(start.elapsed().as_nanos() as f64 / 10000.);
                }
            }
            times.sort_by(f64::total_cmp);
            println!(
                "cost {} {hidden} {active} {} {} {} {}",
                rayon::current_num_threads(),
                times[63],
                times[121],
                times[126],
                times[127]
            );
            std::hint::black_box(&states);
        }
    }
}

#[test]
fn path_uses_copies_and_releases_on_jump_or_edit() {
    let c = course("20-25", false);
    let full = index(&c.boxes);
    let scene = Scene::new(&full);
    let part = |parity| {
        Index::new(
            c.boxes
                .iter()
                .enumerate()
                .rev()
                .filter(|(i, _)| i % 2 == parity)
                .map(|(i, b)| Solid::new(i as u64, *b)),
        )
    };
    let even = part(0);
    let odd = part(1);
    let empty = Index::default();
    let (mut p, commands) = route(&c, "up", 6.);
    let mut b = Body::capsule(0.3, 1.8).unwrap();
    let mut path_ticks = 0;
    for v in commands {
        let m = scene.advance(p, v, b);
        for split in [
            Scene::new(&even).with_copies(&odd),
            Scene::new(&odd).with_copies(&even),
        ] {
            assert_eq!(m, split.advance(p, v, b));
        }
        assert!(m.body.is_supported());
        if m.body.path_lift() > 0 {
            path_ticks += 1;
            assert!(m.body.path_lift() <= 6000);
            let stopped = scene.advance(m.position, Velocity::default(), m.body);
            assert_eq!(m.position, stopped.position);
            let jump = scene.advance(m.position, Velocity::new(0, 5000, 0), m.body);
            assert!(!jump.body.is_supported());
            assert_eq!(jump.position.y, m.position.y + 4749);
            let lost = Scene::new(&empty).advance(m.position, Velocity::default(), m.body);
            assert_eq!(lost.position.y, m.position.y - 251);
            assert!(!lost.body.is_supported());
        }
        p = m.position;
        b = m.body;
    }
    assert!(path_ticks > 0);
}

#[test]
fn a_low_ceiling_rejects_early_lift() {
    let mut c = course("20-25", false);
    let (start, _) = route(&c, "up", 3.);
    let b = Body::capsule(0.3, 1.8).unwrap();
    let run = |boxes: &[LevelBox]| {
        let world = index(boxes);
        let scene = Scene::new(&world);
        let first = scene.advance(start, Velocity::default(), b);
        scene.advance(first.position, Velocity::new(35000, 0, 0), first.body)
    };
    assert!(run(&c.boxes).body.path_lift() > 0);
    c.boxes.push(slab(-1., -0.2, 1.85, 0., 2.));
    let low = run(&c.boxes);
    assert_eq!(low.body.path_lift(), 0);
    assert_eq!(low.position.y, 90000);
}
