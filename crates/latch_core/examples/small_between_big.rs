//! Video: small and light spheres between big and heavy ones, before and
//! after the fix.
//!
//! `cargo run --release -p latch_core --example small_between_big -- record FILE`
//! writes what the solver of this checkout does. Run it on the commit before
//! the fix, then, on this one, with `-- OUT.mp4 FILE` for the video (needs
//! `ffmpeg` with libass).
//!
//! 1. The mixed pile of `order_free_small_between_big`; spheres that are
//!    pressed in are red.
//! 2. Heavy, light, heavy in a row, with their momentum.
//! 3. A mixed pile on one server beside two.

#[path = "../tests/common/mod.rs"]
mod common;
mod order_free_video;

use common::mixed_pair::*;
use common::mixed_scene::*;
use common::pressed_in::{Pile, Watch};
use common::sand_scene::Pos;
use latch_core::scheduler::{Key, TickInputs};
use order_free_video::*;
use std::collections::BTreeMap;
use std::path::Path;

const PASSES: usize = 10;

const BACK: Color = [24, 27, 36];
const PANEL: Color = [30, 35, 47];
const WHITE: Color = [240, 242, 248];
const GRAY: Color = [170, 178, 196];
const BLUE: Color = [74, 158, 255];
const ORANGE: Color = [255, 170, 60];
const GREEN: Color = [80, 220, 130];
const RED: Color = [255, 60, 60];
const PLAIN: Color = [196, 202, 216];
const HEAVY: Color = [150, 105, 215];

// ============================================================================
// What one solver does, kept in a file
// ============================================================================

const PILE: (usize, u64) = (2_880, 1);
const PILE_TICKS: usize = 420;
const SETTLED: usize = 1_500;
const ROW_TICKS: usize = 620;
const ROW_MASS: u32 = 1_000;

struct Recorded {
    /// Places of the pile's spheres, tick by tick.
    pile: Vec<Vec<[i32; 3]>>,
    /// Place and speed of the three in the row, tick by tick.
    row: Vec<[[i32; 2]; 3]>,
    worst: f64,
    worst_at_end: f64,
    passed_through: usize,
}

fn record() -> Recorded {
    let Watch { worst, worst_at_end, passed_through, .. } = Pile::mixed(PILE.0, PILE.1, PASSES).watch(SETTLED);
    let mut pile = Pile::mixed(PILE.0, PILE.1, PASSES).run;
    let pile = (0..PILE_TICKS)
        .map(|_| {
            pile.tick();
            pile.states().values().map(|(p, _)| [p.x, p.y, p.z]).collect()
        })
        .collect();
    let mut row = MixedRun::new(
        MixedScene::of(vec![
            Ball::new(1, [-20_000, 0, 0], 8_000, ROW_MASS).moving([300, 0, 0]),
            Ball::new(2, [0, 0, 0], 2_000, 1),
            Ball::new(3, [5_000, 0, 0], 8_000, ROW_MASS),
        ]),
        empty_space(),
        order_free(PASSES),
    );
    let row = (0..ROW_TICKS)
        .map(|_| {
            row.tick();
            [1, 2, 3].map(|k| row.state(k)).map(|(p, v)| [p.x, i32::from(v.x)])
        })
        .collect();
    Recorded { pile, row, worst, worst_at_end, passed_through }
}

impl Recorded {
    fn save(&self, file: &str) {
        let numbers = [(self.worst * 100.0) as i32, (self.worst_at_end * 100.0) as i32, self.passed_through as i32];
        let pile = self.pile.iter().flatten().flatten().copied();
        let row = self.row.iter().flatten().flatten().copied();
        let bytes: Vec<u8> = numbers.into_iter().chain(pile).chain(row).flat_map(i32::to_le_bytes).collect();
        std::fs::write(file, bytes).expect("cannot write the recording");
    }

    fn load(file: &str) -> Self {
        let bytes = std::fs::read(file).expect("cannot read the recording of the solver before the fix");
        let mut numbers = bytes.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b));
        let mut next = || numbers.next().expect("the recording is too short");
        let (worst, worst_at_end, passed_through) = (f64::from(next()) / 100.0, f64::from(next()) / 100.0, next() as usize);
        let pile = (0..PILE_TICKS).map(|_| (0..PILE.0).map(|_| [0; 3].map(|_| next())).collect()).collect();
        let row = (0..ROW_TICKS).map(|_| [[0; 2]; 3].map(|ball| ball.map(|_| next()))).collect();
        Self { pile, row, worst, worst_at_end, passed_through }
    }
}

// ============================================================================
// Drawing
// ============================================================================

/// The point for (0, 0), and pixels per unit.
#[derive(Clone, Copy)]
struct View {
    x: f32,
    y: f32,
    scale: f32,
}

/// Spheres from the front; those farther back are darker.
fn draw_spheres(canvas: &mut Canvas, view: View, depth: i32, top: f32, mut spheres: Vec<([i32; 3], i32, Color)>) {
    spheres.sort_by_key(|s| (-s.0[2], s.0[0], s.0[1]));
    for (pos, diameter, color) in spheres {
        let (x, y) = (view.x + pos[0] as f32 * view.scale, view.y - pos[1] as f32 * view.scale);
        let r = diameter as f32 * view.scale / 2.0;
        if y - r > top {
            let back = (pos[2] + depth) as f32 / (2 * depth) as f32;
            let shade = 1.0 - 0.5 * back.clamp(0.0, 1.0);
            canvas.disc(x, y, r, color.map(|c| (f32::from(c) * shade) as u8), false);
        }
    }
}

fn half_panels(canvas: &mut Canvas) {
    canvas.rect(0.0, 100.0, 955.0, 985.0, PANEL, 1.0);
    canvas.rect(965.0, 100.0, 1920.0, 985.0, PANEL, 1.0);
}

/// Share of its diameter by which each sphere is pressed into another that
/// is at least as big, in percent.
fn pressed(balls: &[Ball], places: &[[i32; 3]]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..balls.len()).collect();
    order.sort_by_key(|&i| places[i][0]);
    let mut out = vec![0.0f64; balls.len()];
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if places[j][0] - places[i][0] > 7_500 {
                break;
            }
            let (d, e) = (balls[i].body.diameter, balls[j].body.diameter);
            let small = if d <= e { i } else { j };
            let overlap = f64::from(d + e) / 2.0 - distance(Pos::at(places[i]), Pos::at(places[j]));
            out[small] = out[small].max(100.0 * overlap / f64::from(d.min(e)));
        }
    }
    out
}

// ============================================================================
// 1. The mixed pile
// ============================================================================

/// Pressed in by more than this (percent): painted red.
const MARKED: f64 = 20.0;

fn film_pile(video: &mut Video, runs: [&Recorded; 2]) {
    let scene = Pile::mixed(PILE.0, PILE.1, PASSES).run.scene;
    let mut canvas = Canvas::new(BACK);
    let mut so_far = [0.0f64; 2];
    for tick in 8..PILE_TICKS {
        canvas.clear(BACK);
        half_panels(&mut canvas);
        let slow = (14..68).contains(&tick);
        let mut text = vec![
            caption(40, 14, 62, WHITE, "Big, small, heavy and light spheres fall into a box"),
            caption(40, 1000, 46, WHITE, format!("Red = pressed into another by more than {MARKED:.0}% of its width")),
            caption(1440, 1000, 46, if slow { ORANGE } else { GRAY }, if slow { "8x slow motion" } else { "normal speed" }),
        ];
        for (side, run) in runs.into_iter().enumerate() {
            let places = &run.pile[tick];
            let pressed = pressed(&scene.balls, places);
            let view = View { x: 655.0 + 965.0 * side as f32, y: 970.0, scale: 0.0205 };
            let paint = |b: &Ball| if b.body.mass >= 190 { HEAVY } else { PLAIN };
            draw_spheres(&mut canvas, view, 14_000, 105.0, scene.balls.iter().zip(places).map(|(b, &p)| (p, b.body.diameter, paint(b))).collect());
            // On top of everything, or those inside the pile stay hidden.
            let marked = scene.balls.iter().zip(places).zip(&pressed).filter(|(_, p)| **p > MARKED);
            let marked: Vec<_> = marked.map(|((b, &p), _)| ([p[0], p[1], -14_000], b.body.diameter, RED)).collect();
            let count = marked.len();
            draw_spheres(&mut canvas, view, 14_000, 105.0, marked);
            let worst = pressed.iter().copied().fold(0.0, f64::max);
            so_far[side] = so_far[side].max(worst);
            let left = 30 + 965 * side as i32;
            let color = |bad: bool| if bad { RED } else { GREEN };
            text.extend([
                caption(left, 112, 60, [RED, GREEN][side], ["BEFORE", "AFTER"][side]),
                caption(left, 260, 38, GRAY, "Red right now"),
                caption(left, 300, 76, color(count > 0), format!("{count}")),
                caption(left, 430, 38, GRAY, "Deepest so far"),
                caption(left, 470, 76, color(so_far[side] > 40.0), format!("{:.0}%", so_far[side])),
            ]);
            if tick >= 240 {
                text.extend([
                    caption(left, 600, 38, GRAY, "Deepest at rest"),
                    caption(left, 640, 76, WHITE, format!("{:.1}%", run.worst_at_end)),
                    caption(left, 770, 38, GRAY, "Over half pressed"),
                    caption(left, 812, 38, GRAY, "in, or went through"),
                    caption(left, 852, 76, color(run.passed_through > 0), format!("{}x", run.passed_through)),
                ]);
            }
        }
        video.push(&canvas, &text, if slow { 8 } else { 1 });
    }
    println!("pile: deepest seen {so_far:?}, over the whole run {:?}, at rest {:?}, through {:?}", runs.map(|r| r.worst), runs.map(|r| r.worst_at_end), runs.map(|r| r.passed_through));
}

// ============================================================================
// 2. Heavy, light, heavy
// ============================================================================

fn thousands(n: i64) -> String {
    let digits = n.abs().to_string();
    let grouped: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("{}{}", if n < 0 { "-" } else { "" }, grouped.join(","))
}

fn film_row(video: &mut Video, runs: [&Recorded; 2]) {
    let mut canvas = Canvas::new(BACK);
    for tick in 0..ROW_TICKS - 80 {
        canvas.clear(BACK);
        let mut text = vec![
            caption(40, 14, 62, WHITE, "Heavy ball, pebble, heavy ball.  Each heavy one weighs 1,000 pebbles."),
            caption(40, 1000, 46, WHITE, "No bounce: both heavy balls must end with half of the momentum each."),
        ];
        for (side, run) in runs.into_iter().enumerate() {
            let top = 100.0 + 450.0 * side as f32;
            canvas.rect(0.0, top, 1920.0, top + 435.0, PANEL, 1.0);
            // The camera goes with the middle of the two heavy balls.
            let balls = run.row[tick];
            let middle = (balls[0][0] + balls[2][0]) as f32 / 2.0;
            let view = View { x: 960.0, y: top + 290.0, scale: 0.021 };
            for mark in -60..80 {
                let x = view.x + (mark as f32 * 10_000.0 - middle) * view.scale;
                if (0.0..1920.0).contains(&x) {
                    canvas.rect(x - 2.0, top + 385.0, x + 2.0, top + 415.0, GRAY, 0.7);
                }
            }
            canvas.rect(0.0, top + 415.0, 1920.0, top + 418.0, GRAY, 0.7);
            let color = [BLUE, WHITE, ORANGE];
            for (n, width) in [(0, 8_000), (1, 2_000), (2, 8_000)] {
                let x = view.x + (balls[n][0] as f32 - middle) * view.scale;
                canvas.disc(x, view.y, width as f32 * view.scale / 2.0, color[n], false);
            }
            let y = top as i32;
            let momentum = [0, 2].map(|n: usize| i64::from(balls[n][1]) * i64::from(ROW_MASS));
            let total = momentum[0] + momentum[1] + i64::from(balls[1][1]);
            text.extend([
                caption(40, y + 12, 60, [RED, GREEN][side], ["BEFORE", "AFTER"][side]),
                caption(330, y + 12, 38, GRAY, "Momentum left"),
                caption(330, y + 55, 70, BLUE, thousands(momentum[0])),
                caption(830, y + 12, 38, GRAY, "Momentum right"),
                caption(830, y + 55, 70, ORANGE, thousands(momentum[1])),
                caption(1330, y + 12, 38, GRAY, "Sum of all three"),
                caption(1330, y + 55, 70, WHITE, thousands(total)),
            ]);
        }
        video.push(&canvas, &text, 1);
    }
    println!("row: at the end {:?}", runs.map(|r| r.row[ROW_TICKS - 81]));
}

// ============================================================================
// 3. One server beside two
// ============================================================================

const WIDE: i32 = 30_000;
const SERVER_TICKS: usize = 480;

fn film_servers(video: &mut Video) {
    let scene = mixed_pile(620, [-WIDE, 6_000, -5_000], [6_000, 5_000], 11);
    let params = boxed(WIDE, 5_000);
    let mut single = one_mixed_server(&scene, params, order_free(PASSES));
    let mut pair = MixedPair::new(&scene, params, order_free(PASSES), 0, Reach::Groups(20_000.0));
    let diameters = scene.diameters();
    let mut canvas = Canvas::new(BACK);
    let mut same = true;
    let mut most_copied = 0;
    for _ in 0..SERVER_TICKS {
        most_copied = most_copied.max(pair.copied[0].len()).max(pair.copied[1].len());
        single.tick(&TickInputs::new()).unwrap();
        pair.tick(&TickInputs::new());
        // Once wrong, it stays a failure.
        same &= pair.state_hash() == single.state_hash();
        pair.exchange();
        let (truth, found) = (sphere_states(&single), pair.states());
        canvas.clear(BACK);
        half_panels(&mut canvas);
        for (side, states) in [&truth, &found].into_iter().enumerate() {
            let view = View { x: 477.0 + 965.0 * side as f32, y: 940.0, scale: 0.015 };
            let paint = |k: Key, s: &State| match side {
                0 => PLAIN,
                _ if *s != truth[&k] => RED,
                _ => [BLUE, ORANGE][usize::from(pair.servers[1].contains(k))],
            };
            let spheres = |states: &BTreeMap<Key, State>| states.iter().map(|(k, s)| ([s.0.x, s.0.y, s.0.z], diameters[k], paint(*k, s))).collect();
            draw_spheres(&mut canvas, view, 5_000, 105.0, spheres(states));
            canvas.rect(view.x - 452.0, 940.0, view.x + 452.0, 945.0, GRAY, 1.0);
            if side == 1 {
                canvas.rect(view.x - 2.0, 270.0, view.x + 2.0, 940.0, WHITE, 1.0);
            }
        }
        let (color, verdict) = if same { (GREEN, "IDENTICAL: YES") } else { (RED, "IDENTICAL: NO") };
        let text = [
            caption(40, 14, 62, WHITE, "Two servers still get exactly the result of one"),
            caption(40, 112, 56, PLAIN, "ONE SERVER"),
            caption(1005, 112, 56, WHITE, "TWO SERVERS"),
            caption(1005, 178, 60, color, verdict),
            caption(40, 1000, 46, WHITE, "Blue = server A, orange = server B. Compared bit for bit after every tick."),
        ];
        video.push(&canvas, &text, 1);
    }
    println!("servers: identical {same}, {} handed over, at most {most_copied} of {} copied", pair.handed_over, scene.balls.len());
    assert!(same, "the two servers differ from the one");
}

// ============================================================================

fn title(video: &mut Video) {
    let text = [
        caption(120, 270, 100, WHITE, "Small spheres between big ones"),
        caption(120, 430, 64, GRAY, "In a fall they were pressed in by up to 80% of their width."),
        caption(120, 520, 64, GREEN, "Now they get out of the way, and pass the push on."),
        caption(120, 700, 54, GRAY, "Latch Engine, order-free solver, 10 passes"),
    ];
    video.push(&Canvas::new(BACK), &text, 3 * FPS + FPS / 2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [first, second] = args.as_slice() else {
        eprintln!("usage: small_between_big record FILE | small_between_big OUT.mp4 FILE");
        std::process::exit(2);
    };
    let now = record();
    if first == "record" {
        now.save(second);
        return;
    }
    let before = Recorded::load(second);
    let out = Path::new(first);
    let mut video = Video::create(out);
    title(&mut video);
    film_pile(&mut video, [&before, &now]);
    film_row(&mut video, [&before, &now]);
    film_servers(&mut video);
    println!("{}: {:.1} s", out.display(), video.seconds());
    video.finish();
}
