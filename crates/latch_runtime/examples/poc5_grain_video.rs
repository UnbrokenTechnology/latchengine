// PoC 5: the 3D region resolver recorded to video, in real time
//
// Scenes (the swept-contact + sleeping work of latch_core::collision):
//   1. grains poured into a silo, settling until most are asleep
//   2. a fast grain fired into the settled pile, then into a grain wall
//   3. the floor under the pile lowered: the pile wakes and falls
//   4. a jittered pile, awake (it jiggles), then going to sleep
//   5. (with --big N) a silo of N grains: settles, asleep, floor removed,
//      falls and comes to rest again, at its true speed
//
// Run: cargo run --release -p latch_runtime --example poc5_grain_video -- --out DIR
//      [--pour N] [--silo-cols N] [--jitter-cols N] [--jitter-layers N]
//      [--wall-wide N] [--wall-tall N] [--big N] [--measure]
//      [--big-hold-s S] [--big-drop H] [--big-max-s S] [--big-tail-s S]
//      [--realtime-max-s S] [--speedup F[,F...]] [--scenes 1,2a,...]
//
// `--speedup 8` also writes DIR/take<k>_<scene>_8x.mp4, the same take with
// the video clock 8 times faster. `--realtime-max-s` cuts the true-speed
// video (the sped-up ones show the whole take).
//
// `--measure` only simulates and prints ms per tick (no drawing, no video).
// Otherwise every scene becomes DIR/take<k>.mp4 (1920x1080, 60 fps, H.264
// through ffmpeg, with a text overlay), DIR/take<k>.csv (every tick's
// measured time) and DIR/takes.txt for `ffmpeg -f concat`.
//
// Real time: a scene is first simulated alone, timing every tick (the
// game's spawns, the resolver, the buffer swap) on the wall clock and
// keeping a compact snapshot of every grain. It is then drawn offscreen at
// 60 frames per second: the video clock advances 1/60 s per frame and each
// tick takes max(1/60 s, its measured time) of video. A tick that ran
// within the 60 Hz budget (latch_core::time::TICK_RATE_HZ) is shown for
// exactly one frame; a slower tick is held for as many frames as it took.

use latch_core::collision::{
    BoxWalls, GrainComponents, GrainMotion, RegionResolver, ResolverConfig, ResolverStats,
    SleepParams, SphereParams, REST_WOKEN,
};
use latch_core::define_component;
use latch_core::ecs::{Component, EntityId, World};
use latch_core::spawn;
use latch_core::time::TICK_RATE_HZ;

use glam::{Mat4, Vec3};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;
use wgpu::util::DeviceExt;

// ============================================================================
// Grains (the sand model of poc4 and the resolver tests, in 3D)
// ============================================================================

const D: i32 = 2_000; // grain diameter in engine units (1 cm)
const GRAVITY: i16 = -50; // units per tick², straight down
const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const FPS: u32 = 60;
/// Snapshot positions are stored as engine units / 8 in i16.
const SNAPSHOT_SHIFT: i32 = 3;
/// The overlay's ms per tick is the mean of this many recent ticks.
const MS_WINDOW: usize = 15;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Pos {
    x: i32,
    y: i32,
    z: i32,
}
define_component!(Pos, 5_001, "Poc5Pos");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Vel {
    x: i16,
    y: i16,
    z: i16,
    /// The resolver's rest counter (see `SleepParams`).
    rest: u16,
}
define_component!(Vel, 5_002, "Poc5Vel");

impl Vel {
    const ZERO: Self = Self { x: 0, y: 0, z: 0, rest: 0 };
}

struct Sand;

impl GrainComponents for Sand {
    type Position = Pos;
    type Velocity = Vel;

    fn load(p: Pos, v: Vel) -> GrainMotion {
        GrainMotion { pos: [p.x, p.y, p.z], vel: [v.x, v.y, v.z], rest: v.rest }
    }

    fn store(m: GrainMotion) -> (Pos, Vel) {
        let [x, y, z] = m.pos;
        (Pos { x, y, z }, Vel { x: m.vel[0], y: m.vel[1], z: m.vel[2], rest: m.rest })
    }
}

/// The sand model in a box of `±half_width` (x and z) with its floor at y = 0.
fn sand_params(half_width: i32) -> SphereParams {
    let r = D / 2;
    SphereParams {
        diameter: D,
        walls: BoxWalls { min: [-half_width + r, r, -half_width + r], max: [half_width - r, i32::MAX, half_width - r] },
        gravity: [0, GRAVITY, 0],
        contact_margin: D / 4,
        linear_damping: 0.9,
        tangent_friction: 0.2,
        sleep: SleepParams::for_diameter(D),
    }
}

/// A fixed pseudo-random sequence (LCG), `next(bound)` in `0..bound`.
fn lcg(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |bound| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (state >> 33) % bound
    }
}

fn shuffled(count: usize, seed: u64) -> Vec<usize> {
    let mut next = lcg(seed);
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, next(i as u64 + 1) as usize);
    }
    order
}

// ============================================================================
// Recording: timed ticks and per-tick snapshots
// ============================================================================

/// Where the camera looks from, in diameters; it orbits around y.
#[derive(Clone, Copy)]
struct Camera {
    target: [f32; 3],
    distance: f32,
    height: f32,
    yaw: f32,
    /// Radians per second of video.
    orbit: f32,
}

struct TickRecord {
    tick: u64,
    ms: f64,
    grains: usize,
    asleep: usize,
    /// Range of this tick's grains in `Take::grains`.
    start: usize,
    end: usize,
}

struct Take {
    label: String,
    camera: Camera,
    /// Box edges in diameters.
    lines: Vec<[f32; 3]>,
    ticks: Vec<TickRecord>,
    /// Snapshots in memory, or (with `spill`) only the tick being written.
    grains: Vec<[i16; 4]>,
    /// Grains stored so far (in memory or in the spill file).
    stored: usize,
    /// Long takes keep their snapshots in this file instead of memory
    /// (1M grains are 8 MB per tick).
    spill: Option<(std::fs::File, PathBuf)>,
    /// Machine load average (1 min) when the take started.
    load: String,
}

impl Take {
    fn new(label: &str, camera: Camera, lines: Vec<[f32; 3]>) -> Self {
        Self {
            label: label.to_string(),
            camera,
            lines,
            ticks: Vec::new(),
            grains: Vec::new(),
            stored: 0,
            spill: None,
            load: load_average(),
        }
    }

    /// Keep this take's snapshots in `path` (removed when the take is dropped).
    fn spill_to(&mut self, path: PathBuf) {
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).expect("cannot create snapshot file");
        self.spill = Some((file, path));
    }

    /// Stores the snapshot appended to `grains` since `before`; returns its range.
    fn commit(&mut self, before: usize) -> (usize, usize) {
        let n = self.grains.len() - before;
        let start = self.stored;
        self.stored += n;
        if let Some((file, _)) = self.spill.as_mut() {
            file.write_all(bytemuck::cast_slice(&self.grains[before..])).expect("cannot write snapshot file");
            self.grains.truncate(before);
        }
        (start, start + n)
    }

    /// The grains of `tick`, read into `buf` when spilled.
    fn tick_grains<'a>(&'a self, tick: &TickRecord, buf: &'a mut Vec<[i16; 4]>) -> &'a [[i16; 4]] {
        match &self.spill {
            None => &self.grains[tick.start..tick.end],
            Some((file, _)) => {
                use std::os::unix::fs::FileExt;
                buf.resize(tick.end - tick.start, [0; 4]);
                file.read_exact_at(bytemuck::cast_slice_mut(buf), tick.start as u64 * 8).expect("cannot read snapshot file");
                buf
            }
        }
    }
}

impl Drop for Take {
    fn drop(&mut self) {
        if let Some((_, path)) = self.spill.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A world, its resolver and the tick counter.
struct Sim {
    world: World,
    resolver: RegionResolver,
    tick: u64,
    fired: Vec<EntityId>,
}

impl Sim {
    fn new(world: World, params: SphereParams) -> Self {
        Self { world, resolver: RegionResolver::new(params, ResolverConfig::default()), tick: 0, fired: Vec::new() }
    }

    /// One game tick, timed: `game` (spawns, parameter changes), the
    /// resolver, the buffer swap. Records a snapshot into `take` when given.
    fn step(&mut self, take: Option<&mut Take>, game: impl FnOnce(&mut Sim)) -> ResolverStats {
        let started = Instant::now();
        game(self);
        let stats = self.resolver.run::<Sand>(&mut self.world).expect("resolver failed");
        self.world.swap_buffers();
        let ms = started.elapsed().as_secs_f64() * 1e3;
        self.tick += 1;
        if let Some(take) = take {
            let before = take.grains.len();
            self.snapshot(&mut take.grains);
            let (start, end) = take.commit(before);
            take.ticks.push(TickRecord { tick: self.tick, ms, grains: stats.grains, asleep: stats.asleep, start, end });
        }
        stats
    }

    /// Every grain as (x, y, z) / 8 and a color code: 0 asleep, 255 fired,
    /// 1..254 awake by speed.
    fn snapshot(&self, out: &mut Vec<[i16; 4]>) {
        let sleep_ticks = self.resolver.params().sleep.ticks;
        for &arch in self.world.archetypes_with(Pos::id()) {
            let storage = self.world.storage(arch).unwrap();
            let ids = storage.entity_id_pages().unwrap();
            let pos = storage.column(Pos::id()).unwrap().pages_read_typed::<Pos>().unwrap();
            let vel = storage.column(Vel::id()).unwrap().pages_read_typed::<Vel>().unwrap();
            for page in 0..pos.pages().len() {
                for i in 0..pos.pages()[page].len() {
                    let (p, v) = (pos.pages()[page][i], vel.pages()[page][i]);
                    let asleep = sleep_ticks > 0 && v.rest >= sleep_ticks && v.rest != REST_WOKEN;
                    let code = if self.fired.contains(&ids.pages()[page][i]) {
                        255
                    } else if asleep {
                        0
                    } else {
                        let speed = v.x.unsigned_abs().max(v.y.unsigned_abs()).max(v.z.unsigned_abs());
                        1 + (253.0 * (f32::from(speed) / 2_000.0).min(1.0).sqrt()) as i16
                    };
                    let q = |c: i32| (c >> SNAPSHOT_SHIFT).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                    out.push([q(p.x), q(p.y), q(p.z), code]);
                }
            }
        }
    }

    fn fire(&mut self, pos: Pos, vel: Vel) {
        let entity = spawn!(self.world, pos, vel);
        self.fired.push(entity.index());
    }

    /// Highest grain centre, in units.
    fn top(&self) -> i32 {
        let mut top = 0;
        for &arch in self.world.archetypes_with(Pos::id()) {
            let pos = self.world.storage(arch).unwrap().column(Pos::id()).unwrap().pages_read_typed::<Pos>().unwrap();
            for page in pos.pages() {
                top = page.iter().fold(top, |t, p| t.max(p.y));
            }
        }
        top
    }
}

/// The 1-minute load average (macOS `sysctl vm.loadavg`), or "?".
fn load_average() -> String {
    Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.split_whitespace().nth(1).map(str::to_string))
        .unwrap_or_else(|| "?".into())
}

fn share(stats: &ResolverStats) -> f64 {
    stats.asleep as f64 / stats.grains.max(1) as f64
}

/// The edges of a box from `lo` to `hi`, in diameters.
fn box_lines(half_width: i32, lo: i32, hi: i32) -> Vec<[f32; 3]> {
    let (w, lo, hi) = (half_width as f32 / D as f32, lo as f32 / D as f32, hi as f32 / D as f32);
    let corners = [[-w, -w], [w, -w], [w, w], [-w, w]];
    let mut lines = Vec::new();
    for k in 0..4 {
        let (a, b) = (corners[k], corners[(k + 1) % 4]);
        lines.extend([[a[0], lo, a[1]], [b[0], lo, b[1]], [a[0], hi, a[1]], [b[0], hi, b[1]], [a[0], lo, a[1]], [a[0], hi, a[1]]]);
    }
    lines
}

// ============================================================================
// Scenes
// ============================================================================

struct Options {
    out: PathBuf,
    pour: usize,
    silo_cols: usize,
    jitter_cols: usize,
    jitter_layers: usize,
    wall_wide: usize,
    wall_tall: usize,
    emit_cols: usize,
    emit_height: i32,
    big: usize,
    /// Big silo: video seconds shown asleep before the floor drops.
    big_hold_s: f64,
    /// Big silo: how far the floor drops, in silo heights.
    big_drop: f64,
    /// Big silo: stop after this many seconds of measured (true-speed) time.
    big_max_s: f64,
    /// Big silo: stop this many seconds after 90% are asleep again.
    big_tail_s: f64,
    /// Cut the true-speed video after this many seconds (0: no cut).
    realtime_max_s: f64,
    /// Extra sped-up videos of each take, e.g. 8 (video time = true time / 8).
    speedups: Vec<f64>,
    measure: bool,
    /// Takes to measure or record ("1,2a,2b,3,4,5"); the silo of take 1 is
    /// simulated for 2a and 3 either way.
    scenes: Vec<String>,
}

impl Options {
    fn from_args() -> Self {
        let args: Vec<String> = std::env::args().collect();
        let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
        let number = |name: &str, default: usize| value(name).and_then(|v| v.parse().ok()).unwrap_or(default);
        let float = |name: &str, default: f64| value(name).and_then(|v| v.parse().ok()).unwrap_or(default);
        Self {
            out: PathBuf::from(value("--out").unwrap_or_else(|| "poc5_video".into())),
            pour: number("--pour", 6_000),
            silo_cols: number("--silo-cols", 20),
            jitter_cols: number("--jitter-cols", 16),
            jitter_layers: number("--jitter-layers", 30),
            wall_wide: number("--wall-wide", 40),
            wall_tall: number("--wall-tall", 20),
            emit_cols: number("--emit-cols", 8),
            emit_height: number("--emit-height", 24) as i32,
            big: number("--big", 0),
            big_hold_s: float("--big-hold-s", 5.0),
            big_drop: float("--big-drop", 1.0),
            big_max_s: float("--big-max-s", 180.0),
            big_tail_s: float("--big-tail-s", 4.0),
            realtime_max_s: float("--realtime-max-s", 0.0),
            speedups: value("--speedup").map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default(),
            measure: args.iter().any(|a| a == "--measure"),
            scenes: value("--scenes").unwrap_or_else(|| "1,2a,2b,3,4,5".into()).split(',').map(str::to_string).collect(),
        }
    }

    fn wants(&self, scene: &str) -> bool {
        self.scenes.iter().any(|s| s == scene)
    }
}

/// Scene 1: grains rain from a square emitter into the silo; after the
/// last one, the pile settles until 80% are asleep (one more second).
fn pour(sim: &mut Sim, opts: &Options, half_width: i32) -> Take {
    let emit_cols = opts.emit_cols;
    let spacing = D * 5 / 4;
    let emit_y = opts.emit_height * D;
    let h = opts.emit_height as f32;
    let w = opts.silo_cols as f32;
    let camera = Camera { target: [0.0, h * 0.42, 0.0], distance: h.max(w) * 2.3 + 10.0, height: h * 0.55, yaw: 0.6, orbit: 0.08 };
    let mut take = Take::new("1  Pour into a silo, settle, sleep", camera, box_lines(half_width, 0, emit_y + D));
    let mut next = lcg(0x5EED_0001);
    let mut spawned = 0;
    let mut settled_at = None;
    loop {
        let emit_now = spawned < opts.pour && sim.tick % 4 == 0;
        let stats = sim.step(Some(&mut take), |sim| {
            if !emit_now {
                return;
            }
            let half = emit_cols as i32 * spacing / 2;
            for k in 0..emit_cols * emit_cols {
                if spawned == opts.pour {
                    break;
                }
                let (row, col) = ((k / emit_cols) as i32, (k % emit_cols) as i32);
                let mut jitter = |amount: i32| next(2 * amount as u64 + 1) as i32 - amount;
                let pos = Pos { x: -half + spacing / 2 + col * spacing + jitter(150), y: emit_y + jitter(150), z: -half + spacing / 2 + row * spacing + jitter(150) };
                let vel = Vel { x: jitter(40) as i16, y: -500, z: jitter(40) as i16, rest: 0 };
                spawn!(sim.world, pos, vel);
                spawned += 1;
            }
        });
        if spawned == opts.pour && settled_at.is_none() && share(&stats) >= 0.8 {
            settled_at = Some(sim.tick);
        }
        let done = settled_at.is_some_and(|t| sim.tick >= t + FPS as u64);
        let capped = spawned == opts.pour && take.ticks.len() > opts.pour / (emit_cols * emit_cols / 4) + 1_200;
        if done || capped {
            return take;
        }
    }
}

/// Scene 2a: one grain fired straight down into the sleeping pile at 8
/// diameters per tick.
fn shoot_pile(sim: &mut Sim, half_width: i32, camera: Camera) -> Take {
    let top = sim.top();
    let mut take = Take::new("2a  Fast grain (8 D/tick) fired into the sleeping pile", camera, box_lines(half_width, 0, top + 12 * D));
    for k in 0..240 {
        sim.step(Some(&mut take), |sim| {
            if k == 30 {
                sim.fire(Pos { x: 1_234, y: top + 10 * D, z: -777 }, Vel { y: -8 * D as i16, ..Vel::ZERO });
            }
        });
    }
    take
}

/// Scene 2b: a wall of touching grains, 3 thick, standing on the floor;
/// it falls asleep, then a grain hits it at the i16 speed limit (16.4
/// diameters per tick).
fn shoot_wall(opts: &Options) -> Take {
    let half_width = 40 * D;
    let mut world = World::new();
    let wide = opts.wall_wide as i32;
    for layer in 0..opts.wall_tall as i32 {
        for c in -1..=1 {
            for k in 0..wide {
                let pos = Pos { x: c * D, y: D / 2 + layer * D, z: (k - wide / 2) * D + D / 2 };
                spawn!(world, pos, Vel::ZERO);
            }
        }
    }
    let mut sim = Sim::new(world, sand_params(half_width));
    let camera = Camera { target: [0.0, opts.wall_tall as f32 * 0.45, 0.0], distance: 70.0, height: 18.0, yaw: -2.2, orbit: 0.06 };
    let label = "2b  Grain fired at 16.4 D/tick into a 3-thick grain wall";
    let mut take = Take::new(label, camera, box_lines(half_width, 0, 0));
    let row = (opts.wall_tall as i32 / 2) * D + D / 2;
    for k in 0..300 {
        sim.step(Some(&mut take), |sim| {
            if k == 60 {
                sim.fire(Pos { x: -30 * D, y: row + 300, z: 400 }, Vel { x: i16::MAX, ..Vel::ZERO });
            }
        });
    }
    take
}

/// Scene 3: one second of the sleeping pile, then its floor drops 40
/// diameters; the pile wakes, falls, lands and settles again.
fn drop_floor(sim: &mut Sim, half_width: i32) -> Take {
    let drop = 40 * D;
    let camera = Camera { target: [0.0, -8.0, 0.0], distance: 140.0, height: 25.0, yaw: 2.4, orbit: 0.06 };
    let top = sim.top();
    let mut take = Take::new("3  Floor lowered 40 D under the sleeping pile", camera, box_lines(half_width, -drop, top + 4 * D));
    let mut settled_at = None;
    for k in 0..1_200u64 {
        let stats = sim.step(Some(&mut take), |sim| {
            if k == 60 {
                let mut params = *sim.resolver.params();
                params.walls.min[1] -= drop;
                sim.resolver.set_params(params);
            }
        });
        if k > 120 && settled_at.is_none() && share(&stats) >= 0.9 {
            settled_at = Some(k);
        }
        if settled_at.is_some_and(|t| k >= t + FPS as u64) {
            break;
        }
    }
    take
}

/// Scene 4: grains on a lattice of one diameter, each moved by up to 300
/// units per axis (jittered, overlapping), released at once.
fn jittered(opts: &Options) -> Take {
    let (cols, layers) = (opts.jitter_cols, opts.jitter_layers);
    let half_width = (cols as i32 + 2) * D / 2;
    let mut world = World::new();
    let jitter = 300;
    let mut next = lcg(0x9E37_79B9_7F4A_7C15);
    for i in shuffled(cols * cols * layers, 0x9E37_79B9_7F4A_7C15) {
        let (layer, rest) = ((i / (cols * cols)) as i32, i % (cols * cols));
        let (row, col) = ((rest / cols) as i32, (rest % cols) as i32);
        let mut offset = || next(2 * jitter as u64 + 1) as i32 - jitter;
        let pos = Pos { x: -half_width + 2 * D + col * D + offset(), y: D + layer * D + offset(), z: -half_width + 2 * D + row * D + offset() };
        spawn!(world, pos, Vel::ZERO);
    }
    let mut sim = Sim::new(world, sand_params(half_width));
    let h = layers as f32;
    let camera = Camera { target: [0.0, h * 0.5, 0.0], distance: h.max(cols as f32) * 2.2 + 20.0, height: h * 0.55, yaw: 0.9, orbit: 0.07 };
    let mut take = Take::new("4  Jittered pile: awake (slow jiggle), then asleep", camera, box_lines(half_width, 0, (layers as i32 + 1) * D));
    let mut settled_at = None;
    for k in 0..1_200u64 {
        let stats = sim.step(Some(&mut take), |_| {});
        if settled_at.is_none() && share(&stats) >= 0.95 {
            settled_at = Some(k);
        }
        if settled_at.is_some_and(|t| k >= t + FPS as u64) {
            break;
        }
    }
    take
}

/// Scene 5: a silo of touching grains (`grains`, a cube), recorded from its
/// first tick: it settles and falls asleep, is shown asleep for
/// `--big-hold-s`, then its floor drops `--big-drop` x its height. The take runs on
/// until 90% are asleep again (plus `--big-tail-s`) or `--big-max-s` of
/// measured time, whichever comes first. Snapshots go to `spill`.
fn big_silo(grains: usize, opts: &Options, spill: PathBuf) -> Take {
    let cols = (grains as f64).cbrt().round() as usize;
    let layers = grains.div_ceil(cols * cols);
    let half_width = cols as i32 * D / 2;
    let mut world = World::new();
    for layer in 0..layers as i32 {
        for row in 0..cols as i32 {
            for col in 0..cols as i32 {
                let pos = Pos { x: -half_width + D / 2 + col * D, y: D / 2 + layer * D, z: -half_width + D / 2 + row * D };
                spawn!(world, pos, Vel::ZERO);
            }
        }
    }
    let mut sim = Sim::new(world, sand_params(half_width));
    let drop = (opts.big_drop * (layers as i32 * D) as f64) as i32;
    let n = cols * cols * layers;
    let label = format!("5  Big silo ({} grains): settle, asleep, floor removed, fall, rest", thousands(n));
    let h = layers as f32;
    // Frame the whole box, from the lowered floor to the silo top.
    let f = opts.big_drop as f32;
    let camera = Camera { target: [0.0, h * (1.0 - f) / 2.0, 0.0], distance: h * 2.1 * (1.0 + f), height: h * 0.3, yaw: 0.7, orbit: 0.04 };
    let mut take = Take::new(&label, camera, box_lines(half_width, -drop, layers as i32 * D));
    take.spill_to(spill);
    let budget = 1_000.0 / f64::from(TICK_RATE_HZ);
    // Video seconds so far (each tick shows for max(1/60 s, its time)).
    let video_s = |take: &Take| take.ticks.iter().map(|t| t.ms.max(budget)).sum::<f64>() / 1e3;
    let report = |take: &Take, phase: &str| {
        let t = take.ticks.last().unwrap();
        println!("big silo {phase}: tick {} {:.1} ms asleep {} video {:.1} s load {}", t.tick, t.ms, t.asleep, video_s(take), load_average());
    };
    // Settle until 95% asleep (or 300 ticks), then hold.
    let mut asleep_at = None;
    loop {
        let stats = sim.step(Some(&mut take), |_| {});
        if take.ticks.len() % 10 == 0 {
            report(&take, "settle");
        }
        if asleep_at.is_none() && (share(&stats) >= 0.95 || take.ticks.len() >= 300) {
            asleep_at = Some(video_s(&take));
            report(&take, "asleep");
        }
        if asleep_at.is_some_and(|a| video_s(&take) >= a + opts.big_hold_s) {
            break;
        }
    }
    // Floor removed.
    sim.step(Some(&mut take), |sim| {
        let mut params = *sim.resolver.params();
        params.walls.min[1] -= drop;
        sim.resolver.set_params(params);
    });
    report(&take, "floor removed");
    let (mut woke, mut rested_at) = (false, None);
    while video_s(&take) < opts.big_max_s {
        let stats = sim.step(Some(&mut take), |_| {});
        if take.ticks.len() % 10 == 0 {
            report(&take, "fall");
        }
        woke |= share(&stats) < 0.5;
        if woke && rested_at.is_none() && share(&stats) >= 0.9 {
            rested_at = Some(video_s(&take));
            report(&take, "90% asleep again");
        }
        if rested_at.is_some_and(|r| video_s(&take) >= r + opts.big_tail_s) {
            break;
        }
    }
    report(&take, "end");
    take
}

// ============================================================================
// Drawing and encoding
// ============================================================================

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view: [[f32; 4]; 4],
    proj: [[f32; 4]; 4],
}

struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    grain_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    msaa_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    instances: wgpu::Buffer,
}

const SAMPLES: u32 = 4;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl Renderer {
    fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::all(), ..Default::default() });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .expect("no GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("poc5"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits { max_buffer_size: 1 << 30, ..wgpu::Limits::default() },
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))
        .expect("no GPU device");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grain_sphere"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/grain_sphere.wgsl").into()),
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let pipeline = |vs: &str, fs: &str, buffer: wgpu::VertexBufferLayout, topology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), buffers: &[buffer], compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                multiview: None,
                cache: None,
            })
        };
        let grain_pipeline = pipeline(
            "vs_grain",
            "fs_grain",
            wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Instance, attributes: &wgpu::vertex_attr_array![0 => Sint16x4] },
            wgpu::PrimitiveTopology::TriangleList,
        );
        let line_pipeline = pipeline(
            "vs_line",
            "fs_line",
            wgpu::VertexBufferLayout { array_stride: 12, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wgpu::vertex_attr_array![0 => Float32x3] },
            wgpu::PrimitiveTopology::LineList,
        );
        let size = wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 };
        let texture = |format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor { label: None, size, mip_level_count: 1, sample_count: samples, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] })
        };
        let msaa = texture(COLOR_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth = texture(DEPTH_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let target = texture(COLOR_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(WIDTH * HEIGHT * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 8, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self {
            msaa_view: msaa.create_view(&Default::default()),
            depth_view: depth.create_view(&Default::default()),
            target_view: target.create_view(&Default::default()),
            target,
            readback,
            instances,
            device,
            queue,
            grain_pipeline,
            line_pipeline,
            uniform_buffer,
            bind_group,
        }
    }

    /// Draw `grains` and the box edges seen from `camera` at `seconds`;
    /// returns the draw time in ms (upload, GPU work, waiting for it).
    fn draw(&mut self, grains: &[[i16; 4]], lines: &wgpu::Buffer, line_count: u32, camera: &Camera, seconds: f32) -> f64 {
        let started = Instant::now();
        let yaw = camera.yaw + camera.orbit * seconds;
        let target = Vec3::from(camera.target);
        let eye = target + Vec3::new(camera.distance * yaw.cos(), camera.height, camera.distance * yaw.sin());
        let uniforms = Uniforms {
            view: Mat4::look_at_rh(eye, target, Vec3::Y).to_cols_array_2d(),
            proj: Mat4::perspective_rh(40f32.to_radians(), WIDTH as f32 / HEIGHT as f32, 0.5, 5_000.0).to_cols_array_2d(),
        };
        self.queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        let bytes: &[u8] = bytemuck::cast_slice(grains);
        if (bytes.len() as u64) > self.instances.size() {
            self.instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.instances, 0, bytes);
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.msaa_view,
                    resolve_target: Some(&self.target_view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.012, g: 0.014, b: 0.02, a: 1.0 }), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_pipeline(&self.line_pipeline);
            pass.set_vertex_buffer(0, lines.slice(..));
            pass.draw(0..line_count, 0..1);
            if !grains.is_empty() {
                pass.set_pipeline(&self.grain_pipeline);
                pass.set_vertex_buffer(0, self.instances.slice(..bytes.len() as u64));
                pass.draw(0..6, 0..grains.len() as u32);
            }
        }
        self.queue.submit([encoder.finish()]);
        self.device.poll(wgpu::Maintain::Wait);
        started.elapsed().as_secs_f64() * 1e3
    }

    /// Copy the last drawn frame out as RGBA rows.
    fn read_frame(&self, out: &mut Vec<u8>) {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture { texture: &self.target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::ImageCopyBuffer {
                buffer: &self.readback,
                layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(WIDTH * 4), rows_per_image: Some(HEIGHT) },
            },
            wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = self.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map failed"));
        self.device.poll(wgpu::Maintain::Wait);
        out.clear();
        out.extend_from_slice(&slice.get_mapped_range());
        self.readback.unmap();
    }
}

/// Which tick each video frame shows: tick i ends at the video time
/// sum over j <= i of max(1/60 s, ms_j); frame k (time k/60 s) shows the
/// last tick ended by the end of that frame. All ticks within budget give
/// exactly one frame per tick.
///
/// With `speed` > 1 the video clock runs that many times faster (a tick
/// takes max(1/60 s, ms) / speed of video), so frames may skip ticks.
fn frame_ticks(ticks: &[TickRecord], speed: f64) -> Vec<usize> {
    let budget = 1_000.0 / f64::from(TICK_RATE_HZ);
    let mut ends = Vec::with_capacity(ticks.len());
    let mut clock = 0.0;
    for t in ticks {
        clock += (t.ms / budget).max(1.0) / speed;
        ends.push(clock);
    }
    let frames = (clock - 1e-9).ceil() as usize;
    let mut out = Vec::with_capacity(frames);
    let mut i = 0;
    for k in 0..frames {
        while i + 1 < ticks.len() && ends[i + 1] <= (k + 1) as f64 + 1e-9 {
            i += 1;
        }
        out.push(i);
    }
    out
}

fn ass_time(centiseconds: u64) -> String {
    let cs = centiseconds % 100;
    let s = centiseconds / 100;
    format!("{}:{:02}:{:02}.{cs:02}", s / 3600, (s / 60) % 60, s % 60)
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The overlay as ASS subtitles, one event per video frame. Frame k shows
/// at k/60 s; its event runs from floor(100k/60) to floor(100(k+1)/60)
/// centiseconds, so each frame falls inside exactly its own event.
fn write_overlay(path: &Path, take: &Take, frames: &[usize], threads: usize, speed: f64) {
    let mut s = String::new();
    s.push_str("[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 2\n\n");
    s.push_str("[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
    s.push_str("Style: Top,Menlo,30,&H00FFFFFF,&H00FFFFFF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,3,8,0,7,30,30,24,1\n");
    s.push_str("Style: Legend,Menlo,24,&H00D0D0D0,&H00D0D0D0,&H00000000,&H80000000,0,0,0,0,100,100,0,0,3,6,0,1,30,30,24,1\n\n");
    s.push_str("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
    let budget = 1_000.0 / f64::from(TICK_RATE_HZ);
    let total_cs = (frames.len() as u64 * 100).div_ceil(u64::from(FPS));
    s.push_str(&format!(
        "Dialogue: 0,{},{},Legend,,0,0,0,,blue = asleep    orange to yellow = awake (brighter = faster)    red = fired grain\\NLatch Engine region resolver, Apple M1 Max, recorded offscreen; video time = measured tick time\n",
        ass_time(0),
        ass_time(total_cs)
    ));
    for (k, &i) in frames.iter().enumerate() {
        let t = &take.ticks[i];
        let window = &take.ticks[i.saturating_sub(MS_WINDOW - 1)..=i];
        let ms = window.iter().map(|t| t.ms).sum::<f64>() / window.len() as f64;
        let pace = if speed != 1.0 {
            format!("SPED UP {speed}x: video runs {speed} times faster than the measured ticks")
        } else if ms <= budget {
            "real time: 1 tick per frame at 60 Hz".to_string()
        } else {
            "SLOWER than real time: shown at true speed".to_string()
        };
        let elapsed = take.ticks[..=i].iter().map(|t| t.ms.max(budget)).sum::<f64>() / 1e3;
        let text = format!(
            "{}\\Ngrains {}   tick {}   {:.1} ms/tick   {:.1} ticks/s (mean of last {})   {} threads\\Nawake {}   asleep {} ({:.1}%)   true time {:.1} s   {}",
            take.label,
            thousands(t.grains),
            t.tick,
            ms,
            1_000.0 / ms,
            window.len(),
            threads,
            thousands(t.grains - t.asleep),
            thousands(t.asleep),
            100.0 * t.asleep as f64 / t.grains.max(1) as f64,
            elapsed,
            pace
        );
        let start = k as u64 * 100 / u64::from(FPS);
        let end = (k as u64 + 1) * 100 / u64::from(FPS);
        s.push_str(&format!("Dialogue: 0,{},{},Top,,0,0,0,,{text}\n", ass_time(start), ass_time(end)));
    }
    std::fs::write(path, s).expect("cannot write overlay");
}

fn write_csv(path: &Path, take: &Take, frames: &[usize]) {
    let mut held = vec![0usize; take.ticks.len()];
    for &i in frames {
        held[i] += 1;
    }
    let mut s = String::from("tick,ms,grains,asleep,frames_shown\n");
    for (t, h) in take.ticks.iter().zip(held) {
        s.push_str(&format!("{},{:.3},{},{},{h}\n", t.tick, t.ms, t.grains, t.asleep));
    }
    std::fs::write(path, s).expect("cannot write csv");
}

/// Draw every frame of `take` and pipe it through ffmpeg into `video`.
/// Returns (mean, worst) draw ms.
fn encode(renderer: &mut Renderer, take: &Take, video: &Path, overlay: &Path, frames: &[usize]) -> (f64, f64) {
    let lines = renderer.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("lines"),
        contents: bytemuck::cast_slice(&take.lines),
        usage: wgpu::BufferUsages::VERTEX,
    });
    // Keep the file under ~88 MB (7 Mbit/s at most).
    let seconds = frames.len() as f64 / f64::from(FPS);
    let kbps = (88.0 * 8_000.0 / seconds.max(1.0)).min(7_000.0) as u32;
    let mut ffmpeg = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{WIDTH}x{HEIGHT}"), "-framerate", &FPS.to_string(), "-i", "-"])
        .args(["-vf", &format!("ass={}", overlay.display())])
        .args(["-c:v", "libx264", "-preset", "medium", "-crf", "22", "-maxrate", &format!("{kbps}k"), "-bufsize", &format!("{}k", 2 * kbps), "-pix_fmt", "yuv420p", "-r", &FPS.to_string()])
        .arg(video)
        .stdin(Stdio::piped())
        .spawn()
        .expect("cannot start ffmpeg");
    let mut stdin = ffmpeg.stdin.take().unwrap();
    let mut pixels = Vec::new();
    let mut buf = Vec::new();
    let (mut sum, mut worst) = (0.0, 0.0f64);
    for (k, &i) in frames.iter().enumerate() {
        let t = &take.ticks[i];
        let ms = renderer.draw(take.tick_grains(t, &mut buf), &lines, take.lines.len() as u32, &take.camera, k as f32 / FPS as f32);
        sum += ms;
        worst = worst.max(ms);
        renderer.read_frame(&mut pixels);
        stdin.write_all(&pixels).expect("ffmpeg stopped");
    }
    drop(stdin);
    assert!(ffmpeg.wait().expect("ffmpeg failed").success(), "ffmpeg failed");
    (sum / frames.len().max(1) as f64, worst)
}

fn summarize(take: &Take, frames: &[usize]) -> String {
    let ms: Vec<f64> = take.ticks.iter().map(|t| t.ms).collect();
    let mut sorted = ms.clone();
    sorted.sort_by(f64::total_cmp);
    let budget = 1_000.0 / f64::from(TICK_RATE_HZ);
    let over = ms.iter().filter(|&&m| m > budget).count();
    let last = take.ticks.last().unwrap();
    format!(
        "{}: load {} -> {}, grains {} (max {}), {} ticks, {} frames ({:.1} s), ms/tick mean {:.2} median {:.2} p95 {:.2} max {:.2}, {} ticks over {:.2} ms, asleep at end {:.1}%",
        take.label,
        take.load,
        load_average(),
        last.grains,
        take.ticks.iter().map(|t| t.grains).max().unwrap(),
        take.ticks.len(),
        frames.len(),
        frames.len() as f64 / f64::from(FPS),
        ms.iter().sum::<f64>() / ms.len() as f64,
        sorted[sorted.len() / 2],
        sorted[sorted.len() * 95 / 100],
        sorted[sorted.len() - 1],
        over,
        budget,
        100.0 * last.asleep as f64 / last.grains.max(1) as f64
    )
}

fn main() {
    let opts = Options::from_args();
    let threads = rayon::current_num_threads();
    std::fs::create_dir_all(&opts.out).expect("cannot create output folder");
    let mut renderer = if opts.measure { None } else { Some(Renderer::new()) };
    let mut list = String::new();
    let mut index = 0;
    let mut finish = |take: Take, scene: &str| {
        index += 1;
        if !opts.wants(scene) {
            return;
        }
        let mut frames = frame_ticks(&take.ticks, 1.0);
        let summary = summarize(&take, &frames);
        if opts.realtime_max_s > 0.0 {
            let cut = (opts.realtime_max_s * f64::from(FPS)) as usize;
            if frames.len() > cut {
                println!("true-speed video cut at {} s of {:.1} s (tick {})", opts.realtime_max_s, frames.len() as f64 / f64::from(FPS), take.ticks[frames[cut - 1]].tick);
                frames.truncate(cut);
            }
        }
        let csv = opts.out.join(format!("take{index}_{scene}.csv"));
        write_csv(&csv, &take, &frames);
        if let Some(renderer) = renderer.as_mut() {
            let overlay = opts.out.join(format!("take{index}_{scene}.ass"));
            let video = opts.out.join(format!("take{index}_{scene}.mp4"));
            write_overlay(&overlay, &take, &frames, threads, 1.0);
            let (mean, worst) = encode(renderer, &take, &video, &overlay, &frames);
            println!("{summary}, draw ms mean {mean:.2} worst {worst:.2}");
            list.push_str(&format!("file 'take{index}_{scene}.mp4'\n"));
            for &speed in &opts.speedups {
                let frames = frame_ticks(&take.ticks, speed);
                let overlay = opts.out.join(format!("take{index}_{scene}_{speed}x.ass"));
                let video = opts.out.join(format!("take{index}_{scene}_{speed}x.mp4"));
                write_overlay(&overlay, &take, &frames, threads, speed);
                encode(renderer, &take, &video, &overlay, &frames);
                println!("{speed}x: {} frames ({:.1} s)", frames.len(), frames.len() as f64 / f64::from(FPS));
            }
        } else {
            println!("{summary}");
        }
    };

    let silo_scenes = opts.wants("1") || opts.wants("2a") || opts.wants("3");
    if silo_scenes {
        let half_width = opts.silo_cols as i32 * D / 2;
        let mut silo = Sim::new(World::new(), sand_params(half_width));
        let take = pour(&mut silo, &opts, half_width);
        let camera = take.camera;
        finish(take, "1");
        finish(shoot_pile(&mut silo, half_width, Camera { yaw: camera.yaw + 1.2, ..camera }), "2a");
        // The silo waits (untimed) while the grain wall's own world runs.
        if opts.wants("2b") {
            finish(shoot_wall(&opts), "2b");
        }
        if opts.wants("3") {
            finish(drop_floor(&mut silo, half_width), "3");
        }
    } else if opts.wants("2b") {
        finish(shoot_wall(&opts), "2b");
    }
    if opts.wants("4") {
        finish(jittered(&opts), "4");
    }
    if opts.big > 0 && opts.wants("5") {
        let spill = opts.out.join("big_silo_snapshots.bin");
        finish(big_silo(opts.big, &opts, spill), "5");
    }
    drop(finish);
    if !opts.measure {
        std::fs::write(opts.out.join("takes.txt"), list).expect("cannot write takes.txt");
    }
}
