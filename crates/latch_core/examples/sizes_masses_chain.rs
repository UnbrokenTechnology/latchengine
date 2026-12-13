//! Video: spheres of different sizes and masses, and a chain, on two servers.
//!
//! `cargo run --release -p latch_core --example sizes_masses_chain -- OUT.mp4`
//! (needs `ffmpeg` with libass; `--measure` prints the numbers only).
//!
//! 1. A mixed pile falls across the border: one server beside two.
//! 2. A ball 100 and 1,000 times as heavy as a grain falls on light grains.
//! 3. A chain with a heavy ball swings across the border, copied whole and
//!    copied only in part.

#[path = "../tests/common/mod.rs"]
mod common;
mod order_free_video;

use common::mixed_pair::*;
use common::mixed_scene::*;
use common::sand_scene::{DIAMETER, GRAVITY};
use latch_core::collision::{RegionResolver, SphereParams};
use latch_core::scheduler::{Key, TickInputs};
use order_free_video::*;
use std::collections::BTreeMap;
use std::path::Path;

const PASSES: usize = 10;

const BACK: Color = [24, 27, 36];
const PANEL: Color = [30, 35, 47];
const BAD_PANEL: Color = [52, 24, 32];
const WHITE: Color = [240, 242, 248];
const GRAY: Color = [170, 178, 196];
const BLUE: Color = [74, 158, 255];
const ORANGE: Color = [255, 170, 60];
const GREEN: Color = [80, 220, 130];
const RED: Color = [255, 70, 70];
const PLAIN: Color = [196, 202, 216];
const HEAVY: Color = [190, 110, 255];

// ============================================================================
// One server and two, recorded tick by tick
// ============================================================================

/// One sphere in one tick.
#[derive(Clone, Copy)]
struct Seen {
    pos: [i32; 3],
    owner: usize,
    /// Its state is not bit for bit that of the one-server run.
    wrong: bool,
}

struct Recording {
    /// The one-server run.
    truth: Vec<BTreeMap<Key, Seen>>,
    pair: Vec<BTreeMap<Key, Seen>>,
    first_wrong: Option<usize>,
    /// Most copies on one server, changes of owner, largest position error.
    most_copied: usize,
    handed_over: usize,
    error: f64,
    /// Largest stretch of a link in the one-server run, in percent.
    stretch: f64,
}

/// Wrong results are kept: each server goes on from what it computed.
fn record(scene: &MixedScene, params: SphereParams, reach: Reach, ticks: usize) -> Recording {
    let mut single = one_mixed_server(scene, params, order_free(PASSES));
    let mut pair = MixedPair::new(scene, params, order_free(PASSES), 0, reach);
    let mut out = Recording { truth: Vec::new(), pair: Vec::new(), first_wrong: None, most_copied: 0, handed_over: 0, error: 0.0, stretch: 0.0 };
    for t in 0..ticks {
        out.most_copied = out.most_copied.max(pair.copied[0].len()).max(pair.copied[1].len());
        single.tick(&TickInputs::new()).unwrap();
        pair.tick(&TickInputs::new());
        if out.first_wrong.is_none() && pair.state_hash() != single.state_hash() {
            out.first_wrong = Some(t);
        }
        let truth = sphere_states(&single);
        let found = pair.states();
        for (_, link) in &scene.links {
            let now = distance(truth[&link.a].0, truth[&link.b].0);
            out.stretch = out.stretch.max(100.0 * (now / f64::from(link.length) - 1.0).abs());
        }
        pair.exchange();
        let owner = |key: Key| usize::from(pair.servers[1].contains(key));
        out.pair.push(found.iter().map(|(&k, s)| (k, Seen { pos: [s.0.x, s.0.y, s.0.z], owner: owner(k), wrong: *s != truth[&k] })).collect());
        out.truth.push(truth.iter().map(|(&k, s)| (k, Seen { pos: [s.0.x, s.0.y, s.0.z], owner: 0, wrong: false })).collect());
        for (key, state) in &found {
            out.error = out.error.max(distance(state.0, truth[key].0));
        }
    }
    out.handed_over = pair.handed_over;
    out
}

/// Once wrong, it stays a failure.
fn verdict(run: &Recording, tick: usize) -> (Color, &'static str) {
    match run.first_wrong {
        Some(t) if tick >= t => (RED, "IDENTICAL: NO"),
        _ => (GREEN, "IDENTICAL: YES"),
    }
}

// ============================================================================
// Drawing
// ============================================================================

/// Where a scene lies on the screen: the point for (0, 0), and pixels per unit.
#[derive(Clone, Copy)]
struct View {
    x: f32,
    y: f32,
    scale: f32,
}

impl View {
    fn at(&self, pos: [i32; 3]) -> (f32, f32) {
        (self.x + pos[0] as f32 * self.scale, self.y - pos[1] as f32 * self.scale)
    }
}

/// Spheres from the front; those farther back (up to `depth` from the
/// middle) are darker.
fn draw_spheres(canvas: &mut Canvas, view: View, depth: i32, mut spheres: Vec<([i32; 3], i32, Color)>) {
    spheres.sort_by_key(|s| (-s.0[2], s.0[0], s.0[1]));
    for (pos, diameter, color) in spheres {
        let back = (pos[2] + depth) as f32 / (2 * depth) as f32;
        let shade = 1.0 - 0.4 * back.clamp(0.0, 1.0);
        let (x, y) = view.at(pos);
        canvas.disc(x, y, diameter as f32 * view.scale / 2.0, color.map(|c| (f32::from(c) * shade) as u8), false);
    }
}

fn half_panels(canvas: &mut Canvas, colors: [Color; 2]) {
    canvas.rect(0.0, 100.0, 955.0, 980.0, colors[0], 1.0);
    canvas.rect(965.0, 100.0, 1920.0, 980.0, colors[1], 1.0);
}

// ============================================================================
// 1. A mixed pile
// ============================================================================

const PILE_TICKS: usize = 600;
const PILE_HALF: i32 = 30_000;

fn pile() -> MixedScene {
    mixed_pile(620, [-PILE_HALF, 6_000, -5_000], [6_000, 5_000], 11)
}

fn film_pile(video: &mut Video, scene: &MixedScene, run: &Recording) {
    let mut canvas = Canvas::new(BACK);
    let diameters = scene.diameters();
    let scale = 900.0 / (2 * PILE_HALF) as f32;
    let floor = 940.0;
    for frame in 0..PILE_TICKS + FPS {
        let tick = frame.min(PILE_TICKS - 1);
        canvas.clear(BACK);
        half_panels(&mut canvas, [PANEL; 2]);
        let (color, text) = verdict(run, tick);
        for (side, states) in [&run.truth[tick], &run.pair[tick]].into_iter().enumerate() {
            let view = View { x: 477.0 + 965.0 * side as f32, y: floor, scale };
            let paint = |s: &Seen| match side {
                0 => PLAIN,
                _ if s.wrong => RED,
                _ => [BLUE, ORANGE][s.owner],
            };
            draw_spheres(&mut canvas, view, 5_000, states.iter().map(|(k, s)| (s.pos, diameters[k], paint(s))).collect());
            canvas.rect(view.x - 452.0, floor, view.x + 452.0, floor + 5.0, GRAY, 1.0);
            if side == 1 {
                canvas.rect(view.x - 2.0, 270.0, view.x + 2.0, floor, WHITE, 1.0);
            }
        }
        let text = [
            caption(40, 14, 66, WHITE, "Big and small, light and heavy"),
            caption(40, 112, 56, PLAIN, "ONE SERVER"),
            caption(40, 178, 44, GRAY, "the reference"),
            caption(1005, 112, 56, WHITE, "TWO SERVERS"),
            caption(1005, 178, 56, color, text),
            caption(40, 1000, 50, WHITE, "Heaviest : lightest = 1,280 : 1.  Blue = server A, orange = server B."),
        ];
        video.push(&canvas, &text, 1);
    }
}

// ============================================================================
// 2. A heavy ball on light grains
// ============================================================================

const BALL: Key = Key(1 << 20);
const BALL_TICKS: usize = 480;
const BALL_WIDTH: i32 = 4 * DIAMETER;
const BED_HALF: i32 = 24_000;

struct BallRun {
    frames: Vec<Vec<([i32; 3], i32, Color)>>,
    /// Height of the ball's underside over the floor, in grains.
    height: Vec<f64>,
    worst: f64,
    asleep: (usize, usize),
}

fn ball_params() -> SphereParams {
    boxed(BED_HALF, BALL_WIDTH / 2 + 500)
}

fn drop_ball(mass: u32) -> BallRun {
    let bed = common::keyed_pile::jittered_grains(23, 4, 9, 200);
    let mut balls: Vec<Ball> = bed.into_iter().map(|(k, p)| Ball::new(k.0, [p.x, p.y, p.z], DIAMETER, 1)).collect();
    balls.push(Ball::new(BALL.0, [0, 36_000, 0], BALL_WIDTH, mass));
    let mut run = MixedRun::new(MixedScene::of(balls), ball_params(), order_free(PASSES));
    let mut out = BallRun { frames: Vec::new(), height: Vec::new(), worst: 0.0, asleep: (0, 0) };
    let diameters = run.scene.diameters();
    for _ in 0..1_500 {
        run.tick();
        out.worst = out.worst.max(run.overlap().0);
        let states = run.states();
        out.height.push(f64::from(states[&BALL].0.y - BALL_WIDTH / 2) / f64::from(DIAMETER));
        if out.frames.len() < BALL_TICKS {
            let paint = |k: &Key| if *k == BALL { HEAVY } else { [214, 186, 130] };
            out.frames.push(states.iter().map(|(k, s)| ([s.0.x, s.0.y, s.0.z], diameters[k], paint(k))).collect());
        }
    }
    out.asleep = (run.stats.asleep, run.stats.grains);
    out
}

fn film_ball(video: &mut Video, runs: &[(u32, BallRun); 2]) {
    let mut canvas = Canvas::new(BACK);
    let scale = 900.0 / (2 * BED_HALF) as f32;
    let floor = 940.0;
    for tick in 0..BALL_TICKS {
        canvas.clear(BACK);
        half_panels(&mut canvas, [PANEL; 2]);
        let mut text = vec![
            caption(40, 14, 66, WHITE, "A heavy ball falls on light grains"),
            caption(40, 1000, 50, WHITE, "It must stay on top: no sinking in, no shaking."),
        ];
        for (side, (mass, run)) in runs.iter().enumerate() {
            let view = View { x: 477.0 + 965.0 * side as f32, y: floor, scale };
            // Grains in front of the ball would hide it.
            let mut spheres = run.frames[tick].clone();
            let ball = spheres.iter().position(|s| s.2 == HEAVY).map(|i| spheres.swap_remove(i)).unwrap();
            draw_spheres(&mut canvas, view, BALL_WIDTH / 2, spheres);
            draw_spheres(&mut canvas, view, BALL_WIDTH / 2, vec![([ball.0[0], ball.0[1], -BALL_WIDTH / 2], ball.1, ball.2)]);
            canvas.rect(view.x - 452.0, floor, view.x + 452.0, floor + 5.0, GRAY, 1.0);
            let left = 40 + 965 * side as i32;
            text.push(caption(left, 112, 56, HEAVY, format!("{} x as heavy as a grain", grouped(*mass))));
            text.push(caption(left, 182, 46, GRAY, format!("rides {:.1} grains above the floor", run.height[tick])));
        }
        video.push(&canvas, &text, 1);
    }
}

fn grouped(n: u32) -> String {
    if n < 1_000 { n.to_string() } else { format!("{},{:03}", n / 1_000, n % 1_000) }
}

// ============================================================================
// 3. The chain
// ============================================================================

const CHAIN_TICKS: usize = 840;
const LINKS: u64 = 30;
/// Spheres copied in the run that fails for all to see.
const SHORT: usize = 3;

fn swing() -> (MixedScene, SphereParams) {
    let mut scene = chain(LINKS, 2_000, 100, [0.8, -0.6, 0.0]);
    scene.balls.last_mut().unwrap().body.diameter = 5_000;
    (scene, SphereParams { gravity: [0, GRAVITY, 0], ..empty_space() })
}

fn film_chain(video: &mut Video, scene: &MixedScene, runs: [(&Recording, usize); 2]) {
    let mut canvas = Canvas::new(BACK);
    let diameters = scene.diameters();
    let all = scene.balls.len();
    for tick in 0..CHAIN_TICKS {
        canvas.clear(BACK);
        let verdicts = runs.map(|(run, _)| verdict(run, tick));
        half_panels(&mut canvas, verdicts.map(|v| if v.0 == RED { BAD_PANEL } else { PANEL }));
        let mut text = vec![
            caption(40, 14, 66, WHITE, "A chain with a heavy ball swings across the border"),
            caption(40, 1000, 50, WHITE, "Gray = where it should be.  Red = wrong.  Even 29 of 31 copied is not enough."),
        ];
        for (side, (run, copied)) in runs.into_iter().enumerate() {
            let view = View { x: 477.0 + 965.0 * side as f32, y: 330.0, scale: 0.0093 };
            canvas.rect(view.x - 1.5, 260.0, view.x + 1.5, 980.0, WHITE, 0.6);
            let inside = |s: &Seen| {
                let (x, y) = view.at(s.pos);
                (x - view.x).abs() < 450.0 && (130.0..950.0).contains(&y)
            };
            for seen in run.truth[tick].iter().filter(|(k, s)| inside(s) && run.pair[tick][k].wrong) {
                let (x, y) = view.at(seen.1.pos);
                canvas.disc(x, y, diameters[seen.0] as f32 * view.scale / 2.0, [110, 114, 126], false);
            }
            let paint = |s: &Seen| if s.wrong { RED } else { [BLUE, ORANGE][s.owner] };
            let spheres = run.pair[tick].iter().filter(|(_, s)| inside(s)).map(|(k, s)| (s.pos, diameters[k], paint(s))).collect();
            draw_spheres(&mut canvas, view, DIAMETER, spheres);
            let left = 40 + 965 * side as i32;
            let label = if copied >= all { "WHOLE CHAIN COPIED".to_string() } else { format!("ONLY {copied} OF {all} COPIED") };
            text.push(caption(left, 112, 56, WHITE, label));
            text.push(caption(left, 182, 56, verdicts[side].0, verdicts[side].1));
        }
        video.push(&canvas, &text, 1);
    }
}

// ============================================================================

fn title(video: &mut Video) {
    let text = [
        caption(120, 250, 100, WHITE, "Two servers, same bits:"),
        caption(120, 380, 100, WHITE, "now with sizes, weights, chains"),
        caption(120, 600, 64, BLUE, "Blue = server A"),
        caption(700, 600, 64, ORANGE, "Orange = server B"),
        caption(1360, 600, 64, RED, "Red = wrong"),
    ];
    video.push(&Canvas::new(BACK), &text, 4 * FPS);
}

fn rule(video: &mut Video, chain: &Recording) {
    let text = [
        caption(120, 120, 84, WHITE, "What each server must copy"),
        caption(120, 290, 60, WHITE, "Loose bodies: everything within a fixed distance"),
        caption(120, 365, 60, GRAY, "(the biggest body, the fastest step, 10 passes)."),
        caption(120, 500, 60, WHITE, "A chain: all of it, or none."),
        caption(120, 575, 60, GRAY, "A pull goes through the whole chain in one tick."),
        caption(120, 740, 60, GREEN, format!("Chain stretch while swinging: at most {:.2}%", chain.stretch)),
    ];
    video.push(&Canvas::new(BACK), &text, 6 * FPS);
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "sizes_masses_chain.mp4".into());

    let pile = pile();
    let params = boxed(PILE_HALF, 5_000);
    const FASTEST: u32 = 2_000;
    let distance = RegionResolver::new(params, order_free(PASSES)).copy_distance(7_500, FASTEST);
    // The box is narrower than the rule's worst case, which would copy
    // everything; show a distance at which part of it stays uncopied.
    let shown = 20_000.0;
    let pile_run = record(&pile, params, Reach::Groups(shown), PILE_TICKS);
    let masses = pile.balls.iter().map(|b| b.body.mass);
    println!(
        "pile: {} spheres, masses {:?} to {:?}, rule {distance}, copied within {shown}: first wrong {:?}, {} handed over, at most {} copied",
        pile.balls.len(),
        masses.clone().min(),
        masses.max(),
        pile_run.first_wrong,
        pile_run.handed_over,
        pile_run.most_copied
    );
    let balls = [100, 1_000].map(|mass| (mass, drop_ball(mass)));
    for (mass, run) in &balls {
        println!("ball {mass}: worst overlap {:.1}%, height at tick 480 {:.2}, at 1,500 {:.2} grains, asleep {:?}", run.worst, run.height[BALL_TICKS - 1], run.height[1_499], run.asleep);
    }
    let (scene, air) = swing();
    let whole = record(&scene, air, Reach::Groups(1.0), CHAIN_TICKS);
    let short = record(&scene, air, Reach::Nearest(SHORT), CHAIN_TICKS);
    let almost = record(&scene, air, Reach::Nearest(LINKS as usize - 1), CHAIN_TICKS);
    for (name, run) in [("whole", &whole), ("all but 2", &almost), ("short", &short)] {
        println!("chain, {name}: first wrong {:?}, {} handed over, at most {} copied, error up to {:.0} units, stretch {:.3}%", run.first_wrong, run.handed_over, run.most_copied, run.error, run.stretch);
    }
    assert_eq!((pile_run.first_wrong, whole.first_wrong), (None, None));
    assert!(short.first_wrong.is_some() && almost.first_wrong.is_some());
    assert_eq!(pile.balls.iter().map(|b| b.body.mass).max(), Some(1_280));
    if arg == "--measure" {
        return;
    }

    let out = Path::new(&arg);
    let mut video = Video::create(out);
    title(&mut video);
    film_pile(&mut video, &pile, &pile_run);
    film_ball(&mut video, &balls);
    film_chain(&mut video, &scene, [(&whole, scene.balls.len()), (&short, SHORT)]);
    rule(&mut video, &whole);
    println!("{}: {:.1} s", out.display(), video.seconds());
    video.finish();
}
