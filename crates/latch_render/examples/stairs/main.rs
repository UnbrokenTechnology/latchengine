//! Headless trace replay. See docs/walking.md for the clip and metric commands.
use glam::DVec3 as V;
use latch_core::{
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, LevelBox, Position, Velocity,
};
use latch_render::walking::{Event, Frame, Terrain, Travel, Walker};
use std::{fmt::Write as _, fs, hint::black_box, time::Instant};
mod measure;
const DT: f64 = latch_core::time::TICK_DURATION.as_secs_f64();

#[derive(Clone, Copy)]
struct Sample {
    bottom: V,
    travel: Travel,
}

fn slab(x: f64, end: f64, y: f64) -> LevelBox {
    LevelBox::metres([(x + end) / 2., y - 0.02, 0.], [end - x, 0.04, 10.]).unwrap()
}
fn course(name: &str) -> Vec<LevelBox> {
    if name == "flat" {
        return vec![slab(-5., 8., 0.)];
    }
    if name == "kerb" {
        return vec![slab(-4., 0., 0.), slab(0., 4., 0.19)];
    }
    if name == "spiral" {
        return (-5..15)
            .map(|i| {
                let t = (i as f64 + 0.5) * 0.125;
                let h = 0.2 * (i + 1).clamp(0, 10) as f64;
                LevelBox::metres(
                    [2. * t.sin(), h - 0.02, 2. * (1. - t.cos())],
                    [0.36, 0.04, 1.2],
                )
                .unwrap()
                .rotated([0., -t.to_degrees(), 0.])
                .unwrap()
            })
            .collect();
    }
    let (h, d) = if name == "ramp" {
        (0.18, 0.30)
    } else {
        let (a, b) = name
            .split_once('-')
            .expect("course must be rise-depth in cm");
        (
            a.parse::<f64>().unwrap() / 100.,
            b.parse::<f64>().unwrap() / 100.,
        )
    };
    let mut boxes = vec![slab(-4., 0., 0.)];
    if name == "ramp" {
        let angle: f64 = f64::atan2(h, d);
        boxes.push(
            LevelBox::metres(
                [4. * d + 0.02 * angle.sin(), 5. * h - 0.02 * angle.cos(), 0.],
                [10. * h.hypot(d), 0.04, 10.],
            )
            .unwrap()
            .rotated([0., 0., angle.to_degrees()])
            .unwrap(),
        );
        boxes.push(slab(9. * d, 8., 10. * h));
    } else {
        for i in 0..10 {
            let x = i as f64 * d;
            boxes.push(slab(x, x + d, (i + 1) as f64 * h));
        }
        boxes.push(slab(10. * d, 8., 10. * h));
    }
    boxes
}

fn generate(name: &str, mode: &str, speed: f64) -> String {
    let index = Index::new(
        course(name)
            .into_iter()
            .enumerate()
            .map(|(i, b)| Solid::new(i as u64, b)),
    );
    let scene = Scene::new(&index);
    let mut body = Body::capsule(0.3, 1.8).unwrap();
    let down = mode == "down";
    let mut p = Position::metres(
        if down { 3.9 } else { -0.9 },
        0.9 + if down { 1.8 } else { 0. },
        0.,
    )
    .unwrap();
    let mut out = String::from("course,mode,speed,tick,x,y,z,support,tread,raw,vy,dx,dz,jump\n");
    let mut path = vec![(0., 0., 18, false)];
    let mut append = |x: f64, z: f64, jump: bool| {
        let n = (x.hypot(z) / (speed * DT)).ceil();
        path.push((x / n, z / n, n as usize, jump));
    };
    match mode {
        "spiral" => {
            p = Position::metres(-0.85135, 0.9, 0.18837).unwrap();
            for i in -4..12 {
                let a = (i as f64 + 0.5) * 0.125;
                let b = a + 0.125;
                append(2. * (b.sin() - a.sin()), 2. * (a.cos() - b.cos()), false);
            }
        }
        "stop" | "turn" => {
            append(2.26, 0., false);
            path.push((0., 0., 38, false));
            let x: f64 = if mode == "turn" { -2.26 } else { 2.54 };
            let n = (x.abs() / (speed * DT)).ceil();
            path.push((x / n, 0., n as usize, false));
        }
        "jump" => {
            append(2.1, 0., false);
            append(2.7, 0., true);
        }
        "diagonal" => append(4.8, 2.77, false),
        _ => append(if down { -4.8 } else { 4.8 }, 0., false),
    }
    path.push((0., 0., 42, false));
    let mut vy = 0;
    let mut tick = 0;
    for (x, z, n, jump) in path {
        for j in 0..n {
            let takeoff = jump && j == 0;
            let v = Velocity::new(
                (x * 1e5).round() as i32,
                if takeoff { 7400 } else { vy },
                (z * 1e5).round() as i32,
            );
            let m = scene.advance(p, v, body);
            p = m.position;
            body = m.body;
            vy = m.velocity.y;
            let id = body
                .ground()
                .map(|g| g.body.to_string())
                .unwrap_or_default();
            let support = if id.is_empty() { "air" } else { "floor" };
            writeln!(
                out,
                "{name},{mode},{speed},{tick},{},{},{},{support},{id},{},{vy},{},{},{takeoff}",
                p.x,
                p.y,
                p.z,
                !id.is_empty(),
                v.x,
                v.z
            )
            .unwrap();
            tick += 1;
        }
    }
    out
}

fn read(csv: &str, course: &str, mode: &str, speed: f64) -> Vec<Sample> {
    let mut samples = vec![];
    let mut jumping = false;
    for row in csv.lines().skip(1) {
        let c: Vec<_> = row.split(',').collect();
        if c[0] != course || c[1] != mode || c[2].parse::<f64>().unwrap() != speed {
            continue;
        }
        let number = |i: usize| c[i].parse::<f64>().unwrap();
        assert_eq!(
            number(3) as usize,
            samples.len(),
            "expected contiguous ticks from zero"
        );
        let bottom = V::new(number(4), number(5) - 90000., number(6)) / 1e5;
        if c[13] == "true" {
            jumping = true;
        }
        let travel = if c[7] != "air" {
            jumping = false;
            Travel::Supported
        } else if jumping || number(10) != 0. {
            Travel::Air
        } else {
            Travel::Uncertain
        };
        samples.push(Sample { bottom, travel });
    }
    assert!(!samples.is_empty(), "missing trace selection");
    samples
}

fn replay(
    t: &Terrain,
    samples: &[Sample],
    hz: usize,
    mut tick: impl FnMut(usize, Option<Event>),
    mut draw: impl FnMut(V, Frame),
) {
    let mut w = Walker::with_legs(0.91).unwrap();
    let mut next = 0;
    for (i, s) in samples.iter().enumerate() {
        let event = w.advance(t, s.bottom, s.travel);
        tick(i, event);
        while next * 1000 <= i * 16 * hz {
            let a = if i == 0 {
                1.
            } else {
                1. + (next as f64 / (DT * hz as f64) - i as f64)
            };
            let raw = samples[i.saturating_sub(1)].bottom.lerp(s.bottom, a);
            draw(raw, w.frame(t, a));
            next += 1;
        }
    }
}

fn dump(terrain: &Terrain, samples: &[Sample], hz: usize) {
    replay(
        terrain,
        samples,
        hz,
        |_, _| {},
        |raw, f| {
            let p = f.pose.unwrap();
            for v in [
                raw,
                f.eye_base,
                p.hips,
                p.forward,
                p.legs[0].hip,
                p.legs[0].knee,
                p.legs[0].foot,
                p.legs[1].hip,
                p.legs[1].knee,
                p.legs[1].foot,
            ] {
                print!("{:.6},{:.6},{:.6},", v.x, v.y, v.z);
            }
            println!("{},{}", p.legs[0].planted as u8, p.legs[1].planted as u8);
        },
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    match args[1].as_str() {
        "generate" => print!("{}", generate(&args[2], &args[3], args[4].parse().unwrap())),
        "poses" => {
            let text = fs::read_to_string(&args[2]).unwrap();
            let samples = read(&text, &args[3], &args[4], args[5].parse().unwrap());
            dump(
                &Terrain::new(course(&args[3])),
                &samples,
                args[6].parse().unwrap(),
            );
        }
        "measure" => measure::suite(),
        _ => panic!("choose generate, poses or measure"),
    }
}
