// PoC 6: locked sleeping, side by side with today's sleeping, as a video
//
// A pile settles and falls asleep, then its floor is taken away. Both halves
// start from the same sleeping grains:
//   left   TODAY:  every grain wakes and is solved against its neighbours
//   right  LOCKED: the pile is one body (ResolverConfig::lock_sleeping)
//
// Run: cargo run --release -p latch_runtime --example poc6_locked_sleep -- --out DIR
//      [--scenes silo,open,big] [--cols N] [--layers N] [--big N] [--measure]
//      [--big-jitter UNITS] [--big-settle TICKS]
//
//   silo  a disordered pile in a silo; the silo's floor drops 60 diameters
//   open  the same pile; the silo's walls vanish too, so it can spread
//   big   a silo of N grains stacked in a cube, floor drops one silo height;
//         a perfect stack, so all of it sleeps after 30 ticks. With
//         --big-jitter 300 it is disordered sand, part of which stays awake
//
// `silo` and `open` show the same tick on both sides, at half the game's
// speed, so the motion can be compared. `big` shows each side at its true,
// measured speed: a tick takes max(1/60 s, its measured time) of video.
//
// `--measure` prints the numbers without drawing. Otherwise every scene
// becomes DIR/<scene>.mp4 (1920x1080, 60 fps, H.264 through ffmpeg) with
// DIR/<scene>_today.csv and DIR/<scene>_locked.csv, and all of them joined
// become DIR/locked_floor_drop.mp4.

mod grain_video;

use grain_video::*;
use latch_core::collision::{
    measure_penetration, RegionResolver, ResolverConfig, SphereParams, REST_WOKEN,
};
use latch_core::ecs::{Component, World};
use latch_core::spawn;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

/// One tick of game time at the video's frame rate, in ms.
const FRAME_MS: f64 = 1_000.0 / FPS as f64;
/// Frames shown asleep before the floor goes.
const HOLD_FRAMES: usize = 60;
/// Frames the last tick stays on screen.
const TAIL_FRAMES: usize = 60;
/// Snapshot code of a grain locked in a moving cluster.
const LOCKED_MOVING: i16 = 256;
const HALF: usize = WIDTH as usize / 2;

// ============================================================================
// Piles
// ============================================================================

type Grain = (Pos, Vel);

struct Pile {
    grains: Vec<Grain>,
    half_width: i32,
    layers: i32,
    /// Ticks it took to fall asleep.
    settled: usize,
}

fn world_of(grains: &[Grain]) -> World {
    let mut world = World::new();
    for &(pos, vel) in grains {
        spawn!(world, pos, vel);
    }
    world
}

fn grains_of(world: &World) -> Vec<Grain> {
    let mut out = Vec::new();
    for &arch in world.archetypes_with(Pos::id()) {
        let storage = world.storage(arch).unwrap();
        let pos = storage
            .column(Pos::id())
            .unwrap()
            .pages_read_typed::<Pos>()
            .unwrap();
        let vel = storage
            .column(Vel::id())
            .unwrap()
            .pages_read_typed::<Vel>()
            .unwrap();
        for (pos, vel) in pos.pages().iter().zip(vel.pages()) {
            out.extend(pos.iter().copied().zip(vel.iter().copied()));
        }
    }
    out
}

/// `cols × cols × layers` grains on a lattice one diameter wide, each moved
/// by up to `jitter` units per axis, in a box with `spare` diameters of room,
/// run until all sleep (or for `limit` ticks).
fn settled_pile(cols: usize, layers: usize, jitter: i32, spare: i32, limit: usize) -> Pile {
    let half_width = (cols as i32 + spare) * D / 2;
    let mut next = lcg(0x9E37_79B9_7F4A_7C15);
    let mut offset = || {
        if jitter == 0 {
            0
        } else {
            next(2 * jitter as u64 + 1) as i32 - jitter
        }
    };
    let mut grains = Vec::with_capacity(cols * cols * layers);
    let edge = (cols as i32 - 1) * D / 2;
    for i in shuffled(cols * cols * layers, 0x9E37_79B9_7F4A_7C15) {
        let (layer, rest) = ((i / (cols * cols)) as i32, i % (cols * cols));
        let (row, col) = ((rest / cols) as i32, (rest % cols) as i32);
        let lift = if jitter == 0 { D / 2 } else { D };
        let pos = Pos {
            x: col * D - edge + offset(),
            y: lift + layer * D + offset(),
            z: row * D - edge + offset(),
        };
        grains.push((pos, Vel::ZERO));
    }
    let mut world = world_of(&grains);
    let config = ResolverConfig {
        lock_sleeping: true,
        ..ResolverConfig::default()
    };
    let mut resolver = RegionResolver::new(sand_params(half_width), config);
    let mut settled = 0;
    while settled < limit {
        settled += 1;
        let stats = resolver.run::<Sand>(&mut world).expect("resolver failed");
        world.swap_buffers();
        if settled % 100 == 0 {
            println!(
                "  settling: tick {settled}, {} of {} asleep",
                stats.asleep, stats.grains
            );
        }
        if stats.asleep == stats.grains {
            break;
        }
    }
    Pile {
        grains: grains_of(&world),
        half_width,
        layers: layers as i32,
        settled,
    }
}

// ============================================================================
// One side of the picture
// ============================================================================

struct Tick {
    ms: f64,
    asleep: usize,
    falling: usize,
    unlocked: usize,
    /// Pairs listed, and times a grain was moved by the solver.
    contacts: u64,
    grain_solves: u64,
    /// Median vertical speed, in units per tick (down is positive).
    speed: i32,
    grains: Vec<[i16; 4]>,
}

struct Side {
    name: &'static str,
    /// Cost of one tick of the sleeping pile (median of a few).
    asleep_ms: f64,
    asleep: Tick,
    /// Ticks since the floor went.
    ticks: Vec<Tick>,
    /// Worst overlap in percent of a diameter: asleep, and at the end.
    overlap: (f64, f64),
}

struct Run {
    lock: bool,
    max_ticks: usize,
    /// Stop after this much measured time, as shown on screen.
    max_s: f64,
    /// Stop this many ticks after every grain sleeps again.
    rest_ticks: usize,
}

fn run_side(pile: &Pile, dropped: &SphereParams, run: &Run) -> Side {
    let mut world = world_of(&pile.grains);
    let config = ResolverConfig {
        lock_sleeping: run.lock,
        ..ResolverConfig::default()
    };
    let mut resolver = RegionResolver::new(sand_params(pile.half_width), config);
    let overlap =
        |world: &World| 100.0 * measure_penetration::<Sand>(world, D).unwrap().max / f64::from(D);
    let before = overlap(&world);
    let mut step = |resolver: &mut RegionResolver, params: Option<SphereParams>| {
        let started = Instant::now();
        if let Some(params) = params {
            resolver.set_params(params);
        }
        let stats = resolver.run::<Sand>(&mut world).expect("resolver failed");
        world.swap_buffers();
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let (grains, speed) = snapshot(&world, resolver.params().sleep.ticks);
        Tick {
            ms,
            asleep: stats.asleep,
            falling: stats.falling,
            unlocked: stats.unlocked,
            contacts: stats.contacts,
            grain_solves: stats.grain_solves,
            speed,
            grains,
        }
    };
    let mut held: Vec<Tick> = (0..9).map(|_| step(&mut resolver, None)).collect();
    let asleep_ms = median(held.iter().map(|t| t.ms));
    let asleep = held.pop().unwrap();
    let mut ticks: Vec<Tick> = Vec::new();
    let (mut shown, mut resting) = (0.0, 0);
    while ticks.len() < run.max_ticks && shown < run.max_s && resting <= run.rest_ticks {
        let tick = step(&mut resolver, ticks.is_empty().then_some(*dropped));
        shown += tick.ms.max(FRAME_MS) / 1e3;
        resting = if tick.asleep == tick.grains.len() && tick.falling == 0 {
            resting + 1
        } else {
            0
        };
        ticks.push(tick);
    }
    let after = overlap(&world);
    Side {
        name: if run.lock { "LOCKED" } else { "TODAY" },
        asleep_ms,
        asleep,
        ticks,
        overlap: (before, after),
    }
}

/// Every grain as (x, y, z) / 8 and a color code, and the median fall speed.
fn snapshot(world: &World, sleep_ticks: u16) -> (Vec<[i16; 4]>, i32) {
    let grains = grains_of(world);
    let mut speeds: Vec<i16> = grains.iter().map(|g| g.1.y).collect();
    let middle = speeds.len() / 2;
    let median = -i32::from(*speeds.select_nth_unstable(middle).1);
    let q = |c: i32| (c >> SNAPSHOT_SHIFT).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    let code = |v: &Vel| {
        let speed =
            v.x.unsigned_abs()
                .max(v.y.unsigned_abs())
                .max(v.z.unsigned_abs());
        match v.rest >= sleep_ticks && v.rest != REST_WOKEN {
            true if speed > 0 => LOCKED_MOVING,
            true => 0,
            false => 1 + (253.0 * (f32::from(speed) / 2_000.0).min(1.0).sqrt()) as i16,
        }
    };
    (
        grains
            .iter()
            .map(|(p, v)| [q(p.x), q(p.y), q(p.z), code(v)])
            .collect(),
        median,
    )
}

fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut values: Vec<f64> = values.collect();
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

impl Side {
    /// The tick on which the locked pile landed (index into `ticks`).
    fn landed_at(&self) -> Option<usize> {
        let all = self.asleep.grains.len();
        self.ticks.iter().position(|t| t.unlocked * 2 > all)
    }

    fn report(&self, fall_ticks: usize) {
        let fall = &self.ticks[..fall_ticks.min(self.ticks.len())];
        let last = fall.last().unwrap();
        let ms = |t: &[Tick]| {
            (
                median(t.iter().map(|t| t.ms)),
                t.iter().map(|t| t.ms).fold(0.0, f64::max),
            )
        };
        let (mid, worst) = ms(fall.get(1..).unwrap_or(&[]));
        println!(
            "  {:6}: asleep {:.2} ms; first tick {:.1} ms; fall ({} ticks) median {mid:.2} worst {worst:.1} ms; speed at its end {} of {} ({:.1}% of free fall); solver moves per grain and tick {:.2}, contacts {}",
            self.name,
            self.asleep_ms,
            fall[0].ms,
            fall.len(),
            last.speed,
            free_fall(fall.len()),
            100.0 * f64::from(last.speed) / f64::from(free_fall(fall.len())),
            fall.iter().map(|t| t.grain_solves).sum::<u64>() as f64 / (fall.len() * last.grains.len()) as f64,
            fall.iter().map(|t| t.contacts).sum::<u64>() / fall.len() as u64,
        );
        if let Some(at) = self.landed_at() {
            let (mid, worst) = ms(&self.ticks[at + 1..]);
            println!(
                "          landing tick {:.1} ms; the {} ticks after it median {mid:.1} worst {worst:.1} ms",
                self.ticks[at].ms,
                self.ticks.len() - at - 1
            );
        }
        println!(
            "          overlap {:.1}% asleep, {:.1}% at the end; {} ticks run",
            self.overlap.0,
            self.overlap.1,
            self.ticks.len()
        );
    }

    fn write_csv(&self, path: &Path) {
        let mut s = String::from("tick,ms,asleep,falling,unlocked,contacts,grain_solves,median_fall_speed,free_fall_speed\n");
        for (i, t) in self.ticks.iter().enumerate() {
            s.push_str(&format!(
                "{},{:.3},{},{},{},{},{},{},{}\n",
                i + 1,
                t.ms,
                t.asleep,
                t.falling,
                t.unlocked,
                t.contacts,
                t.grain_solves,
                t.speed,
                free_fall(i + 1)
            ));
        }
        std::fs::write(path, s).expect("cannot write csv");
    }
}

/// Free-fall speed after `ticks` ticks, in units per tick.
fn free_fall(ticks: usize) -> i32 {
    -i32::from(GRAVITY) * ticks as i32
}

// ============================================================================
// Video
// ============================================================================

struct Scene {
    name: &'static str,
    title: String,
    camera: Camera,
    lines: Vec<[f32; 3]>,
    /// Frames per tick, or `None` for true measured speed.
    frames_per_tick: Option<usize>,
    /// [today, locked]
    sides: [Side; 2],
}

/// Tick shown on each frame after the hold (index into `ticks`).
fn frame_ticks(side: &Side, frames_per_tick: Option<usize>) -> Vec<usize> {
    let mut frames = Vec::new();
    let mut clock = 0.0;
    for (i, tick) in side.ticks.iter().enumerate() {
        // The tick is being computed: the last state stays on screen.
        clock += frames_per_tick.map_or((tick.ms / FRAME_MS).max(1.0), |n| n as f64);
        while ((frames.len() + 1) as f64) < clock - 1e-9 {
            frames.push(if frames_per_tick.is_some() {
                i
            } else {
                i.saturating_sub(1)
            });
        }
        frames.push(i);
    }
    frames
}

fn big_number(n: u64) -> String {
    match n {
        0 => "0".into(),
        1..=999_999 => thousands(n as usize),
        _ => format!("{:.1} million", n as f64 / 1e6),
    }
}

/// The four lines over one half of the picture; `at` is the tick shown.
fn caption(side: &Side, at: Option<usize>) -> String {
    let grains = side.asleep.grains.len();
    let locked = side.name == "LOCKED";
    let head = if locked {
        "LOCKED: the sleeping pile is one body"
    } else {
        "TODAY: every grain wakes"
    };
    let (tick, ms, cost) = match at {
        None => (&side.asleep, side.asleep_ms, "asleep".to_string()),
        Some(i) => {
            let worst = side.ticks[..=i].iter().map(|t| t.ms).fold(0.0, f64::max);
            (
                &side.ticks[i],
                side.ticks[i].ms,
                format!("worst so far {worst:.0}"),
            )
        }
    };
    let speed = match at {
        None => "at rest, floor still there".to_string(),
        Some(i) if side.landed_at().is_some_and(|l| i >= l) => match tick.asleep == grains {
            true => "landed, asleep and locked again".to_string(),
            false => "landed: unlocked, normal solver".to_string(),
        },
        Some(i) if !locked && i > 30 && tick.speed < i32::from(-GRAVITY) => {
            "most grains have landed".to_string()
        }
        Some(i) => {
            let free = free_fall(i + 1);
            format!(
                "fall speed {} of {free} ({:.0}% of free fall)",
                tick.speed,
                100.0 * f64::from(tick.speed) / f64::from(free)
            )
        }
    };
    format!(
        "{{\\b1}}{head}{{\\b0}}\\N{} grains   tick {}\\N{ms:.1} ms per tick ({cost})\\Nsolver moves this tick: {}\\N{speed}",
        thousands(grains),
        at.map_or(0, |i| i + 1),
        big_number(tick.grain_solves),
    )
}

fn write_overlay(path: &Path, scene: &Scene, frames: &[Vec<Option<usize>>; 2]) {
    let mut s = String::from("[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 2\n\n[V4+ Styles]\n");
    s.push_str("Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
    for (name, size, align, left) in [
        ("Side0", 32, 7, 30),
        ("Side1", 32, 7, HALF + 30),
        ("Foot", 28, 2, 0),
    ] {
        s.push_str(&format!(
            "Style: {name},Menlo,{size},&H00FFFFFF,&H00FFFFFF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,3,8,0,{align},{left},0,24,1\n"
        ));
    }
    s.push_str("\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
    let total = frames[0].len();
    s.push_str(&format!(
        "Dialogue: 0,{},{},Foot,,0,0,0,,{}\\Nblue = asleep   green = locked, moving as one body   orange to yellow = awake, brighter = faster\n",
        ass_time(0),
        ass_time((total as u64 * 100).div_ceil(u64::from(FPS))),
        scene.title
    ));
    for (k, side) in scene.sides.iter().enumerate() {
        // One event per run of equal frames.
        let mut start = 0;
        for f in 1..=total {
            if f < total && frames[k][f] == frames[k][start] {
                continue;
            }
            let time = |frame: usize| ass_time(frame as u64 * 100 / u64::from(FPS));
            s.push_str(&format!(
                "Dialogue: 0,{},{},Side{k},,0,0,0,,{}\n",
                time(start),
                time(f),
                caption(side, frames[k][start])
            ));
            start = f;
        }
    }
    std::fs::write(path, s).expect("cannot write overlay");
}

/// Draw both sides, put the middle half of each picture next to each other,
/// and encode.
fn encode(renderer: &mut Renderer, scene: &Scene, out: &Path) {
    let mut frames = [0, 1].map(|k| {
        let mut f = vec![None; HOLD_FRAMES];
        f.extend(
            frame_ticks(&scene.sides[k], scene.frames_per_tick)
                .into_iter()
                .map(Some),
        );
        f
    });
    let total = frames[0].len().max(frames[1].len()) + TAIL_FRAMES;
    for f in &mut frames {
        let last = *f.last().unwrap();
        f.resize(total, last);
    }
    let overlay = out.join(format!("{}.ass", scene.name));
    write_overlay(&overlay, scene, &frames);
    let lines = renderer.line_buffer(&scene.lines);
    let mut ffmpeg = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &format!("{WIDTH}x{HEIGHT}"),
            "-framerate",
            &FPS.to_string(),
            "-i",
            "-",
        ])
        .args(["-vf", &format!("ass={}", overlay.display())])
        .args([
            "-c:v",
            "libx264",
            "-profile:v",
            "high",
            "-level",
            "4.2",
            "-preset",
            "medium",
            "-crf",
            "20",
            "-maxrate",
            "12M",
            "-bufsize",
            "24M",
        ])
        .args([
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-r",
            &FPS.to_string(),
        ])
        .arg(out.join(format!("{}.mp4", scene.name)))
        .stdin(Stdio::piped())
        .spawn()
        .expect("cannot start ffmpeg");
    let mut stdin = ffmpeg.stdin.take().unwrap();
    let row = WIDTH as usize * 4;
    let mut picture = vec![0u8; row * HEIGHT as usize];
    let mut pixels = Vec::new();
    for f in 0..total {
        for (k, side) in scene.sides.iter().enumerate() {
            // The camera stands still, so an unchanged tick needs no new drawing.
            if f > 0 && frames[k][f] == frames[k][f - 1] {
                continue;
            }
            let tick = frames[k][f].map_or(&side.asleep, |i| &side.ticks[i]);
            renderer.draw(
                &tick.grains,
                &lines,
                scene.lines.len() as u32,
                &scene.camera,
                0.0,
            );
            renderer.read_frame(&mut pixels);
            for y in 0..HEIGHT as usize {
                let from = y * row + HALF / 2 * 4;
                let to = y * row + k * HALF * 4;
                picture[to..to + HALF * 4].copy_from_slice(&pixels[from..from + HALF * 4]);
            }
        }
        // A line between the halves.
        for y in 0..HEIGHT as usize {
            let at = y * row + (HALF - 1) * 4;
            picture[at..at + 8].copy_from_slice(&[120, 130, 150, 255, 120, 130, 150, 255]);
        }
        stdin.write_all(&picture).expect("ffmpeg stopped");
    }
    drop(stdin);
    assert!(
        ffmpeg.wait().expect("ffmpeg failed").success(),
        "ffmpeg failed"
    );
    println!(
        "  {}.mp4: {:.1} s",
        scene.name,
        total as f64 / f64::from(FPS)
    );
}

// ============================================================================
// Scenes
// ============================================================================

struct Options {
    out: PathBuf,
    scenes: Vec<String>,
    cols: usize,
    layers: usize,
    big: usize,
    /// Big silo: units each grain is moved off its place in the stack (0: a
    /// perfect stack), and the most ticks it may take to settle.
    big_jitter: usize,
    big_settle: usize,
    measure: bool,
}

impl Options {
    fn from_args() -> Self {
        let args: Vec<String> = std::env::args().collect();
        let value = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let number = |name: &str, default: usize| {
            value(name).and_then(|v| v.parse().ok()).unwrap_or(default)
        };
        Self {
            out: PathBuf::from(value("--out").unwrap_or_else(|| "poc6_video".into())),
            scenes: value("--scenes")
                .unwrap_or_else(|| "silo,open,big".into())
                .split(',')
                .map(str::to_string)
                .collect(),
            cols: number("--cols", 30),
            layers: number("--layers", 40),
            big: number("--big", 1_000_000),
            big_jitter: number("--big-jitter", 0),
            big_settle: number("--big-settle", 300),
            measure: args.iter().any(|a| a == "--measure"),
        }
    }
}

/// The silo's parameters with its floor `drop` diameters lower and its walls
/// `room` diameters further out.
fn dropped_params(pile: &Pile, drop: i32, room: i32) -> SphereParams {
    let mut params = sand_params(pile.half_width);
    params.walls.min[1] -= drop * D;
    for a in [0, 2] {
        params.walls.min[a] -= room * D;
        params.walls.max[a] += room * D;
    }
    params
}

fn scene(
    name: &'static str,
    title: String,
    pile: &Pile,
    drop: i32,
    room: i32,
    runs: [Run; 2],
    frames_per_tick: Option<usize>,
) -> Scene {
    let dropped = dropped_params(pile, drop, room);
    println!("{name}: {title}");
    println!(
        "  asleep after {} ticks, {} threads",
        pile.settled,
        rayon::current_num_threads()
    );
    let [today, locked] = runs.map(|run| run_side(pile, &dropped, &run));
    let fall = locked.landed_at().unwrap_or(locked.ticks.len());
    today.report(fall);
    locked.report(fall);
    let width = (2 * (pile.half_width / D + room)) as f32;
    let height = (pile.layers + drop) as f32;
    let camera = Camera {
        target: [0.0, (pile.layers - drop) as f32 / 2.0 + height * 0.04, 0.0],
        distance: (height * 2.15).max(width * 2.4) + width * 0.5,
        height: height * 0.35,
        yaw: 0.6,
        orbit: 0.0,
    };
    let lines = box_lines(
        pile.half_width + room * D,
        -drop * D,
        if room > 0 { -drop * D } else { pile.layers * D },
    );
    Scene {
        name,
        title,
        camera,
        lines,
        frames_per_tick,
        sides: [today, locked],
    }
}

fn main() {
    let opts = Options::from_args();
    std::fs::create_dir_all(&opts.out).expect("cannot create output folder");
    let mut renderer = (!opts.measure).then(Renderer::new);
    let wants = |name: &str| opts.scenes.iter().any(|s| s == name);
    let mut joined = String::new();
    let mut finish = |scene: Scene| {
        for side in &scene.sides {
            side.write_csv(&opts.out.join(format!(
                "{}_{}.csv",
                scene.name,
                side.name.to_lowercase()
            )));
        }
        if let Some(renderer) = renderer.as_mut() {
            encode(renderer, &scene, &opts.out);
            joined.push_str(&format!("file '{}.mp4'\n", scene.name));
        }
    };
    let run = |lock, max_ticks, max_s, rest_ticks| Run {
        lock,
        max_ticks,
        max_s,
        rest_ticks,
    };

    if wants("silo") || wants("open") {
        let pile = settled_pile(opts.cols, opts.layers, 300, 2, 4_000);
        let same = |ticks| {
            [
                run(false, ticks, f64::INFINITY, ticks),
                run(true, ticks, f64::INFINITY, ticks),
            ]
        };
        if wants("silo") {
            let title = "1. Silo floor removed.  Same tick on both sides, half speed".to_string();
            finish(scene("silo", title, &pile, 60, 0, same(150), Some(2)));
        }
        if wants("open") {
            let title =
                "2. Silo floor and walls removed.  Same tick on both sides, half speed".to_string();
            finish(scene("open", title, &pile, 40, 25, same(300), Some(2)));
        }
    }
    if wants("big") {
        let cols = (opts.big as f64).cbrt().round() as usize;
        let pile = settled_pile(
            cols,
            cols,
            opts.big_jitter as i32,
            if opts.big_jitter > 0 { 2 } else { 0 },
            opts.big_settle,
        );
        let dropped = dropped_params(&pile, cols as i32, 0);
        let title = "3. Neatly stacked silo, floor removed.  Each side at its true measured speed"
            .to_string();
        // Today runs as long as the locked side needs on screen.
        let locked = run_side(&pile, &dropped, &run(true, 400, f64::INFINITY, 60));
        let seconds = locked.ticks.iter().map(|t| t.ms.max(FRAME_MS)).sum::<f64>() / 1e3;
        let runs = [
            run(false, 400, seconds, 400),
            run(true, 400, f64::INFINITY, 60),
        ];
        drop(locked);
        finish(scene("big", title, &pile, cols as i32, 0, runs, None));
    }

    if !opts.measure {
        let list = opts.out.join("scenes.txt");
        std::fs::write(&list, joined).expect("cannot write scenes.txt");
        let ok = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
            ])
            .arg(&list)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(opts.out.join("locked_floor_drop.mp4"))
            .status()
            .expect("cannot start ffmpeg")
            .success();
        assert!(ok, "ffmpeg could not join the scenes");
    }
}
