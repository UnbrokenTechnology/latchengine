//! Video: two servers solve the same contacts and stay bit-identical.
//!
//! `cargo run --release -p latch_core --example order_free_two_server -- OUT.mp4`
//! (needs `ffmpeg` with libass; `--measure` prints the numbers only).
//!
//! 1. 40 cars in a queue, pushed from behind: one server, two servers with
//!    10 copied cars, two servers with 9.
//! 2. How deep the copies must go: the first wrong tick for every depth.
//! 3. A block of sand collapsing across the border, copied deep enough and
//!    too shallow.
//! 4. The same sand with today's solver and the order-free one.

#[path = "../tests/common/mod.rs"]
mod common;
mod order_free_video;

use common::car_queue::*;
use common::keyed_pile::{jittered_grains, keyed_world};
use common::sand_scene::{params, states_by_entity, Pos, Sand, Vel, DIAMETER};
use common::server_pair::*;
use common::sim_tick::run_tick;
use latch_core::collision::{measure_penetration, RegionResolver, ResolverConfig, SphereParams};
use latch_core::scheduler::{Key, Simulation, TickInputs};
use order_free_video::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const PASSES: usize = 10;

const BACK: Color = [24, 27, 36];
const WHITE: Color = [240, 242, 248];
const GRAY: Color = [150, 158, 176];
const BLUE: Color = [74, 158, 255];
const ORANGE: Color = [255, 170, 60];
const GREEN: Color = [80, 220, 130];
const RED: Color = [255, 70, 70];
const PLAIN: Color = [196, 202, 216];

fn order_free() -> ResolverConfig {
    ResolverConfig { order_free: true, iterations: PASSES, ..ResolverConfig::default() }
}

// ============================================================================
// Two servers, recorded tick by tick
// ============================================================================

/// What the two servers know at the end of one tick.
struct Moment {
    /// Every body: position, owner (0 or 1), and whether it differs from
    /// the one-server run.
    bodies: Vec<([i32; 3], usize, bool)>,
    /// Indices into `bodies` copied to server 0 and to server 1.
    copied: [Vec<usize>; 2],
    /// Largest distance between a body and the one-server run's, in units.
    error: f64,
}

struct Recording {
    moments: Vec<Moment>,
    first_wrong: Option<usize>,
}

impl Recording {
    /// The readout for the tick shown: once wrong, it stays a failure.
    fn verdict(&self, tick: usize) -> (Color, String) {
        match self.first_wrong.filter(|&t| tick >= t) {
            None => (GREEN, "IDENTICAL: YES".into()),
            Some(t) => (RED, format!("IDENTICAL: NO, first wrong at tick {t}")),
        }
    }
}

/// Run one server and two servers side by side for `ticks`. Wrong results
/// are kept: each server goes on from what it computed.
fn record(mut single: Simulation, mut pair: ServerPair, ticks: u64, inputs: impl Fn(u64) -> TickInputs) -> Recording {
    let (mut moments, mut first_wrong) = (Vec::new(), None);
    for t in 0..ticks {
        let inputs = inputs(t);
        single.tick(&inputs).unwrap();
        pair.tick(&inputs);
        if first_wrong.is_none() && pair.state_hash() != single.state_hash() {
            first_wrong = Some(t as usize);
        }
        let truth = states(&single);
        let split = [states(&pair.servers[0]), states(&pair.servers[1])];
        let mut index = BTreeMap::new();
        let mut moment = Moment { bodies: Vec::new(), copied: [Vec::new(), Vec::new()], error: 0.0 };
        for (owner, part) in split.iter().enumerate() {
            for (key, state) in part {
                let (pos, right) = (state.0, truth[key].0);
                let apart = [pos.x - right.x, pos.y - right.y, pos.z - right.z].map(f64::from);
                moment.error = moment.error.max(apart.iter().map(|v| v * v).sum::<f64>().sqrt());
                index.insert(*key, moment.bodies.len());
                moment.bodies.push(([pos.x, pos.y, pos.z], owner, *state != truth[key]));
            }
        }
        pair.exchange();
        // Show each body with the server that owns it from here on.
        for (key, &i) in &index {
            moment.bodies[i].1 = usize::from(pair.servers[1].contains(*key));
        }
        for to in 0..2 {
            moment.copied[to] = pair.copied_keys(to).iter().map(|k| index[k]).collect();
        }
        moments.push(moment);
    }
    Recording { moments, first_wrong }
}

/// Engine units (10 µm) as a readable length.
fn length(units: f64) -> String {
    match units {
        u if u < 1.0 => "less than 0.01 mm".into(),
        u if u < 1_000.0 => format!("{:.2} mm", u / 100.0),
        u if u < 100_000.0 => format!("{:.1} cm", u / 1_000.0),
        u => format!("{:.1} m", u / 100_000.0),
    }
}

// ============================================================================
// 1. Cars
// ============================================================================

const CAR_TICKS: u64 = 960;

fn record_cars(depth: usize, ticks: u64) -> Recording {
    let single = one_server(&cars(), car_params(), order_free());
    let pair = ServerPair::new(&cars(), car_params(), order_free(), MIDDLE, Copies::Nearest(depth));
    record(single, pair, ticks, driver_inputs)
}

fn car_x(units: i32) -> f32 {
    960.0 + units as f32 * (930.0 / (ROAD + CAR / 2) as f32)
}

/// One lane: the cars `view` knows (0 or 1: that server's own and copied
/// cars; `None`: everything, in one color).
fn draw_lane(canvas: &mut Canvas, y: f32, moment: &Moment, view: Option<usize>, blink: bool) {
    let half = (car_x(CAR) - car_x(0)) / 2.0 - 1.5;
    let (top, bottom) = (y - 17.0, y + 17.0);
    // The road, with a wall at each end.
    canvas.rect(30.0, y + 20.0, 1890.0, y + 22.0, [58, 64, 80], 1.0);
    for x in [24.0, 1890.0] {
        canvas.rect(x, y - 22.0, x + 6.0, y + 22.0, GRAY, 1.0);
    }
    let mut draw = |&([x, _, _], owner, wrong): &([i32; 3], usize, bool), copy: bool| {
        let cx = car_x(x);
        let color = match view {
            None => PLAIN,
            Some(_) if wrong && !copy && blink => RED,
            Some(_) => [BLUE, ORANGE][owner],
        };
        if copy {
            canvas.outline(cx - half, top, cx + half, bottom, 3.0, color);
        } else {
            canvas.rect(cx - half, top, cx + half, bottom, color, 1.0);
            canvas.rect(cx - half * 0.35, top + 7.0, cx + half * 0.55, bottom - 7.0, BACK, 0.45);
        }
    };
    match view {
        None => moment.bodies.iter().for_each(|b| draw(b, false)),
        Some(server) => {
            moment.copied[server].iter().for_each(|&i| draw(&moment.bodies[i], true));
            moment.bodies.iter().filter(|b| b.1 == server).for_each(|b| draw(b, false));
        }
    }
}

fn film_cars(video: &mut Video, enough: &Recording, short: &Recording) {
    let mut canvas = Canvas::new(BACK);
    for tick in 0..CAR_TICKS as usize {
        canvas.clear(BACK);
        let mut text = vec![
            caption(40, 22, 54, WHITE, "40 cars in a queue, the rear car pushes"),
            caption(1640, 32, 40, GRAY, format!("tick {tick}")),
            caption(40, 112, 38, GRAY, "ONE SERVER computes everything (the reference)"),
        ];
        draw_lane(&mut canvas, 186.0, &enough.moments[tick], None, false);
        for (run, copies, y) in [(enough, 10, 250.0), (short, 9, 610.0)] {
            let moment = &run.moments[tick];
            let (color, verdict) = run.verdict(tick);
            let wrong = color == RED;
            canvas.rect(0.0, y, WIDTH as f32, y + 336.0, if wrong { [52, 24, 32] } else { [30, 35, 47] }, 1.0);
            let border = car_x(MIDDLE);
            canvas.rect(border - 2.0, y + 130.0, border + 2.0, y + 326.0, WHITE, 1.0);
            draw_lane(&mut canvas, y + 186.0, moment, Some(0), tick % 20 < 14);
            draw_lane(&mut canvas, y + 286.0, moment, Some(1), tick % 20 < 14);
            let top = y as i32;
            text.push(caption(40, top + 12, 46, WHITE, format!("TWO SERVERS, {copies} cars copied")));
            text.push(caption(1000, top + 12, 46, color, verdict));
            let wrong_now = moment.bodies.iter().filter(|b| b.2).count();
            let detail = if wrong && wrong_now == 0 {
                "right again at this moment, by luck".into()
            } else if wrong {
                format!("wrong cars now: {wrong_now}, position off by up to {}", length(moment.error))
            } else {
                "every car, every bit, checked every tick".into()
            };
            text.push(caption(1000, top + 68, 34, GRAY, detail));
            text.push(caption(40, top + 118, 34, BLUE, "server A: own cars filled, copies hollow"));
            text.push(caption(40, top + 222, 34, ORANGE, "server B: own cars filled, copies hollow"));
            text.push(caption(border as i32 + 14, top + 114, 34, WHITE, "border"));
        }
        let note = if tick < PUSH_TICKS as usize {
            "Both servers solve the cars at the border themselves. They never send each other a result."
        } else {
            "A car that crosses the border changes server and color. Red = different from one server."
        };
        text.push(caption(40, 990, 40, WHITE, note));
        video.push(&canvas, &text, 1);
    }
}

// ============================================================================
// 2. Depth chart
// ============================================================================

fn film_depths(video: &mut Video, first_wrong: &[Option<usize>], checked: u64) {
    let mut canvas = Canvas::new(BACK);
    let mut text = vec![
        caption(40, 22, 54, WHITE, "How many cars must be copied?"),
        caption(40, 96, 38, GRAY, format!("First tick where two servers differ from one server (green: checked for {checked} ticks)")),
    ];
    for (depth, wrong) in first_wrong.iter().enumerate() {
        let y = 170.0 + depth as f32 * 51.0;
        let full = 1_150.0;
        let (width, color, label) = match wrong {
            Some(t) => {
                // Logarithmic: 28 and 423 ticks both have to be readable.
                let share = ((*t as f32 + 1.0).ln() / (checked as f32).ln()).min(1.0);
                (full * share * 0.85, RED, format!("wrong at tick {t}"))
            }
            None => (full, GREEN, "never wrong".to_string()),
        };
        canvas.rect(250.0, y, 250.0 + width, y + 38.0, color, 0.9);
        let row = y as i32 - 4;
        text.push(caption(40, row, 40, WHITE, format!("{depth} copied")));
        text.push(caption(270 + width as i32, row, 40, color, label));
    }
    text.push(caption(40, 846, 42, WHITE, "Why 10: the solver makes 10 passes per tick, and a push moves one car per pass."));
    text.push(caption(40, 904, 42, WHITE, "So car 11 cannot matter before the next tick, and by then new copies have arrived."));
    text.push(caption(40, 980, 34, GRAY, "Bar lengths are on a logarithmic scale."));
    video.push(&canvas, &text, 11 * FPS);
}

// ============================================================================
// 3. Sand across the border
// ============================================================================

const SAND_TICKS: usize = 420;
/// Half the box, in diameters.
const SAND_HALF: i32 = 50;

fn sand_params() -> SphereParams {
    let mut params = params(SAND_HALF * DIAMETER);
    (params.walls.min[2], params.walls.max[2]) = (-3 * DIAMETER / 2, 3 * DIAMETER / 2);
    params
}

/// A block 44 wide and 14 high, a little off the middle.
fn sand() -> Scene {
    jittered_grains(44, 3, 14, 300)
        .into_iter()
        .map(|(key, p)| (key, Pos { x: p.x + 3 * DIAMETER, ..p }, Vel::ZERO))
        .collect()
}

fn record_sand(distance: u64) -> Recording {
    let single = one_server(&sand(), sand_params(), order_free());
    let pair = ServerPair::new(&sand(), sand_params(), order_free(), 0, Copies::Within(distance));
    record(single, pair, SAND_TICKS as u64, |_| TickInputs::new())
}

/// The sand's longest step in one tick, over the whole run.
fn longest_step() -> u32 {
    let mut single = one_server(&sand(), sand_params(), order_free());
    let mut longest = 0.0f64;
    for _ in 0..SAND_TICKS {
        for (_, v) in states(&single).values() {
            // The step the next tick looks ahead: velocity plus gravity.
            let step = [f64::from(v.x), f64::from(v.y) - 50.0, f64::from(v.z)];
            longest = longest.max(step.iter().map(|c| c * c).sum::<f64>().sqrt());
        }
        single.tick(&TickInputs::new()).unwrap();
    }
    longest.ceil() as u32
}

/// Draw grains seen from the front into a panel whose floor middle is at
/// `(cx, floor)`.
fn draw_grains(canvas: &mut Canvas, cx: f32, floor: f32, scale: f32, grains: &mut [([i32; 3], Color, bool)]) {
    grains.sort_by_key(|g| (-g.0[2], g.0[0], g.0[1]));
    for &([x, y, z], color, hollow) in grains.iter() {
        // Farther rows are darker.
        let shade = 0.62 + 0.38 * (1.0 - (z + DIAMETER) as f32 / (2 * DIAMETER) as f32).clamp(0.0, 1.0);
        let d = DIAMETER as f32;
        canvas.disc(cx + x as f32 / d * scale, floor - y as f32 / d * scale, scale / 2.0, color.map(|c| (f32::from(c) * shade) as u8), hollow);
    }
}

fn film_sand(video: &mut Video, runs: [(&Recording, u64); 2]) {
    let mut canvas = Canvas::new(BACK);
    let scale = 9.2;
    for frame in 0..SAND_TICKS + FPS {
        let tick = frame.min(SAND_TICKS - 1);
        canvas.clear(BACK);
        let mut text = vec![
            caption(40, 22, 54, WHITE, "Sand collapsing across the border"),
            caption(1640, 32, 40, GRAY, format!("tick {tick}")),
        ];
        for (k, (run, copied)) in runs.into_iter().enumerate() {
            let y = 110.0 + 440.0 * k as f32;
            let moment = &run.moments[tick];
            let (color, verdict) = run.verdict(tick);
            canvas.rect(0.0, y, WIDTH as f32, y + 425.0, if color == RED { [52, 24, 32] } else { [30, 35, 47] }, 1.0);
            let floor = y + 400.0;
            let top = y as i32;
            text.push(caption(40, top + 12, 46, WHITE, format!("{copied} grains deep copied")));
            text.push(caption(1000, top + 12, 46, color, verdict));
            let wrong = moment.bodies.iter().filter(|b| b.2).count();
            let detail = if color == RED {
                format!("wrong grains now: {wrong} of {}", moment.bodies.len())
            } else {
                "every grain, every bit, checked every tick".into()
            };
            text.push(caption(1000, top + 68, 34, GRAY, detail));
            for (server, name) in ["server A sees", "server B sees"].into_iter().enumerate() {
                let cx = 480.0 + 960.0 * server as f32;
                let own_color = [BLUE, ORANGE][server];
                let other_color = [ORANGE, BLUE][server];
                let mut grains: Vec<_> = moment.copied[server].iter().map(|&i| (moment.bodies[i].0, other_color, true)).collect();
                grains.extend(moment.bodies.iter().filter(|b| b.1 == server).map(|&(p, _, wrong)| (p, if wrong { RED } else { own_color }, false)));
                draw_grains(&mut canvas, cx, floor, scale, &mut grains);
                canvas.rect(cx - 1.5, y + 160.0, cx + 1.5, floor, WHITE, 1.0);
                canvas.rect(cx - scale * SAND_HALF as f32, floor, cx + scale * SAND_HALF as f32, floor + 3.0, GRAY, 1.0);
                text.push(caption(40 + 960 * server as i32, top + 118, 36, own_color, name));
            }
        }
        canvas.rect(958.0, 235.0, 962.0, 535.0, BACK, 1.0);
        canvas.rect(958.0, 675.0, 962.0, 975.0, BACK, 1.0);
        text.push(caption(40, 1000, 38, WHITE, "Filled = the server's own grains.  Hollow = copies.  White line = border.  Red = wrong."));
        video.push(&canvas, &text, 1);
    }
}

// ============================================================================
// 4. Today's solver and the order-free one
// ============================================================================

struct Look {
    grains: Vec<([i32; 3], Color, bool)>,
    /// Worst and average overlap now, in percent of a diameter.
    worst: f64,
    mean: f64,
    asleep: usize,
}

fn look_at_pile(order_free: bool) -> Vec<Look> {
    let grains: Vec<(Key, Pos)> = sand().into_iter().map(|(key, pos, _)| (key, pos)).collect();
    let mut world = keyed_world(&grains, 1);
    let mut resolver = RegionResolver::new(sand_params(), ResolverConfig { order_free, ..ResolverConfig::default() });
    let percent = 100.0 / f64::from(DIAMETER);
    (0..2 * SAND_TICKS)
        .map(|_| {
            let stats = run_tick(&mut world, &mut resolver);
            let report = measure_penetration::<Sand>(&world, DIAMETER).unwrap();
            let grains = states_by_entity(&world)
                .into_iter()
                .map(|(_, p, v)| ([p.x, p.y, p.z], if v.rest >= 30 && v.rest != u16::MAX { BLUE } else { ORANGE }, false))
                .collect();
            Look { grains, worst: report.max * percent, mean: report.total / report.overlapping_pairs.max(1) as f64 * percent, asleep: stats.asleep }
        })
        .collect()
}

fn film_quality(video: &mut Video, mut sides: [Vec<Look>; 2]) {
    let mut canvas = Canvas::new(BACK);
    let ticks = sides[0].len();
    let titles = ["TODAY'S SOLVER: the visiting order matters", "ORDER-FREE SOLVER: any order, same bits"];
    for frame in (0..ticks + 2 * FPS).step_by(2) {
        let tick = frame.min(ticks - 1);
        canvas.clear(BACK);
        let mut text = vec![
            caption(40, 22, 54, WHITE, "What does it cost? The same sand, both with 10 passes"),
            caption(1640, 32, 40, GRAY, format!("tick {tick}")),
        ];
        for (k, side) in sides.iter_mut().enumerate() {
            let y = 110.0 + 440.0 * k as f32;
            canvas.rect(0.0, y, WIDTH as f32, y + 425.0, [30, 35, 47], 1.0);
            let look = &mut side[tick];
            let total = look.grains.len();
            draw_grains(&mut canvas, 960.0, y + 400.0, 18.0, &mut look.grains);
            canvas.rect(60.0, y + 400.0, 1860.0, y + 403.0, GRAY, 1.0);
            let top = y as i32;
            text.push(caption(40, top + 12, 44, WHITE, titles[k]));
            text.push(caption(40, top + 70, 36, GRAY, format!("overlap now: worst {:.1}% of a grain, average {:.2}%     asleep: {} of {total}", look.worst, look.mean, look.asleep)));
        }
        text.push(caption(40, 1000, 38, WHITE, "Orange = awake.  Blue = asleep.  Double speed."));
        video.push(&canvas, &text, 1);
    }
}

// ============================================================================

fn title(video: &mut Video) {
    let canvas = Canvas::new(BACK);
    let text = [
        caption(120, 260, 84, WHITE, "Two servers, one physics result"),
        caption(120, 420, 50, GRAY, "The solver no longer cares in which order contacts are solved."),
        caption(120, 500, 50, GRAY, "So both servers can solve the contacts at their border,"),
        caption(120, 570, 50, GRAY, "and get the same bits. No owner needed."),
        caption(120, 720, 50, BLUE, "Blue = server A"),
        caption(560, 720, 50, ORANGE, "Orange = server B"),
        caption(1040, 720, 50, RED, "Red = wrong"),
    ];
    video.push(&canvas, &text, 5 * FPS);
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "order_free_two_server.mp4".into());

    let enough = record_cars(PASSES, CAR_TICKS);
    let short = record_cars(PASSES - 1, CAR_TICKS);
    assert_eq!(enough.first_wrong, None);
    const CHECKED: u64 = 10_000;
    let first_wrong: Vec<Option<usize>> = (0..=PASSES + 2).map(|depth| record_cars(depth, if depth < PASSES { 1_000 } else { CHECKED }).first_wrong).collect();
    println!("cars: first wrong tick by copied cars {first_wrong:?}; with 9 the last tick has {} wrong cars, furthest off {}", short.moments.last().unwrap().bodies.iter().filter(|b| b.2).count(), length(short.moments.iter().map(|m| m.error).fold(0.0, f64::max)));

    let step = longest_step();
    let distance = RegionResolver::new(sand_params(), order_free()).copy_distance(DIAMETER as u32, step);
    let deep = distance.div_ceil(DIAMETER as u64);
    println!("sand: {} grains, longest step {step}, copies must reach {distance} units = {deep} diameters", sand().len());
    let deep_run = record_sand(deep * DIAMETER as u64);
    assert_eq!(deep_run.first_wrong, None);
    let crowd = deep_run.moments.iter().map(|m| m.copied.iter().map(Vec::len).max().unwrap()).max().unwrap();
    println!("sand: at most {crowd} copies on one server");
    let mut seen = BTreeSet::new();
    for diameters in [1, 2, 3, 4, 5, 6, 8, 10, 12] {
        let run = record_sand(diameters * DIAMETER as u64);
        println!("sand: {diameters} diameters copied: wrong from tick {:?}, {} wrong at the end", run.first_wrong, run.moments.last().unwrap().bodies.iter().filter(|b| b.2).count());
        seen.insert(run.first_wrong);
    }
    let looks = [look_at_pile(false), look_at_pile(true)];
    for (name, side) in ["today", "order-free"].iter().zip(&looks) {
        let last = side.last().unwrap();
        println!("sand, {name}: at the end worst overlap {:.1}%, average {:.2}%, asleep {}", last.worst, last.mean, last.asleep);
    }
    if arg == "--measure" {
        return;
    }

    let out = Path::new(&arg);
    let mut video = Video::create(out);
    title(&mut video);
    film_cars(&mut video, &enough, &short);
    film_depths(&mut video, &first_wrong, CHECKED);
    film_sand(&mut video, [(&deep_run, deep), (&record_sand(5 * DIAMETER as u64), 5)]);
    film_quality(&mut video, looks);
    println!("{}: {:.1} s", out.display(), video.seconds());
    video.finish();
}
