//! Spheres of different sizes and masses, and links between them.

use super::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{Alternates, Remainder, DistanceLink, RegionResolver, ResolverConfig, ResolverStats, SphereBody, SphereParams};
use latch_core::ecs::{Component, World};
use latch_core::scheduler::Key;
use latch_core::spawn;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub struct Ball {
    pub key: Key,
    pub pos: [i32; 3],
    pub vel: [i16; 3],
    pub body: SphereBody,
}

impl Ball {
    pub fn new(key: u64, pos: [i32; 3], diameter: i32, mass: u32) -> Self {
        Self { key: Key(key), pos, vel: [0; 3], body: SphereBody { diameter, mass } }
    }

    pub fn moving(self, vel: [i16; 3]) -> Self {
        Self { vel, ..self }
    }
}

/// Spheres and the links between them, each with its key.
#[derive(Clone, Debug, Default)]
pub struct MixedScene {
    pub balls: Vec<Ball>,
    pub links: Vec<(Key, DistanceLink)>,
}

/// Link keys start here, above every sphere's.
pub const LINK_KEYS: u64 = 1 << 32;

impl MixedScene {
    pub fn of(balls: Vec<Ball>) -> Self {
        Self { balls, links: Vec::new() }
    }

    pub fn link(&mut self, a: Key, b: Key, length: i32) {
        let key = Key(LINK_KEYS + self.links.len() as u64);
        self.links.push((key, DistanceLink::new(a, b, length as u32)));
    }

    pub fn diameters(&self) -> BTreeMap<Key, i32> {
        self.balls.iter().map(|b| (b.key, b.body.diameter)).collect()
    }

    /// Spawn everything, spheres and links, in an order shuffled by `order`.
    pub fn world(&self, order: u64) -> World {
        let mut world = World::new();
        for i in super::sand_scene::shuffled(self.balls.len() + self.links.len(), order) {
            if let Some(b) = self.balls.get(i) {
                let vel = Vel { x: b.vel[0], y: b.vel[1], z: b.vel[2], ..Vel::ZERO };
                spawn!(world, b.key, Pos::at(b.pos), vel, b.body);
            } else {
                let (key, link) = self.links[i - self.balls.len()];
                spawn!(world, key, link);
            }
        }
        world
    }
}

pub fn order_free(iterations: usize) -> ResolverConfig {
    ResolverConfig { order_free: true, iterations, alternates: alternates(), ..ResolverConfig::default() }
}

/// The issue #63 alternates named in `ALT` (comma separated), so that every
/// suite can be run with any of them: `sleep` or `sleep=UNITS`.
pub fn alternates() -> Alternates {
    let mut alt = Alternates::default();
    let names = std::env::var("ALT").unwrap_or_default();
    for name in names.split(',').filter(|n| !n.is_empty()) {
        let (name, value) = name.split_once('=').unwrap_or((name, ""));
        match name {
            "sleep" => alt.sleepers_pass = value.parse().unwrap_or(2),
            "keep" => alt.sleepers_keep = true,
            "follow" => alt.estimate_follows = value.parse().unwrap_or(1),
            "exact" => alt.estimate_exact = true,
            "fullstep" => alt.estimate_full_step = true,
            "rem" => alt.remainder = match value { "contact" => Remainder::InContact, "never" => Remainder::Never, _ => panic!("rem={value}") },
            "cut" => alt.cut_off = value.parse().unwrap_or(2),
            "cutall" => (alt.cut_off, alt.cut_off_in_contact) = (value.parse().unwrap_or(2), true),
            _ => panic!("unknown alternate {name}"),
        }
    }
    alt
}

/// One server running a mixed scene without the scheduler.
pub struct MixedRun {
    pub world: World,
    pub resolver: RegionResolver,
    pub scene: MixedScene,
    pub stats: ResolverStats,
}

pub type State = (Pos, Vel);

impl MixedRun {
    pub fn new(scene: MixedScene, params: SphereParams, config: ResolverConfig) -> Self {
        Self { world: scene.world(1), resolver: RegionResolver::new(params, config), scene, stats: ResolverStats::default() }
    }

    pub fn tick(&mut self) {
        self.stats = self.resolver.run::<Sand>(&mut self.world).unwrap();
        self.world.swap_buffers();
    }

    pub fn ticks(&mut self, n: usize) {
        (0..n).for_each(|_| self.tick());
    }

    pub fn states(&self) -> BTreeMap<Key, State> {
        states_by_key(&self.world)
    }

    pub fn state(&self, key: u64) -> State {
        self.states()[&Key(key)]
    }

    /// Worst and average overlap, in percent of the smaller sphere of a pair.
    pub fn overlap(&self) -> (f64, f64) {
        overlap_percent(&self.scene, &self.states())
    }

    /// Length of every link now, in link order, as a share of what it should be.
    pub fn link_lengths(&self) -> Vec<f64> {
        let states = self.states();
        self.scene.links.iter().map(|(_, l)| distance(states[&l.a].0, states[&l.b].0) / f64::from(l.length)).collect()
    }

    /// Sum of mass times velocity.
    pub fn momentum(&self) -> [f64; 3] {
        let states = self.states();
        let mut sum = [0.0; 3];
        for b in self.scene.balls.iter().filter(|b| b.body.mass != SphereBody::IMMOVABLE) {
            let v = states[&b.key].1;
            for (s, v) in sum.iter_mut().zip([v.x, v.y, v.z]) {
                *s += f64::from(b.body.mass) * f64::from(v);
            }
        }
        sum
    }
}

pub fn states_by_key(world: &World) -> BTreeMap<Key, State> {
    let mut out = BTreeMap::new();
    for &archetype in world.archetypes_with(Pos::id()) {
        let storage = world.storage(archetype).unwrap();
        let keys = storage.column(Key::id()).unwrap().pages_read_typed::<Key>().unwrap();
        let pos = storage.column(Pos::id()).unwrap().pages_read_typed::<Pos>().unwrap();
        let vel = storage.column(Vel::id()).unwrap().pages_read_typed::<Vel>().unwrap();
        for ((keys, pos), vel) in keys.pages().iter().zip(pos.pages()).zip(vel.pages()) {
            out.extend(keys.iter().zip(*pos).zip(*vel).map(|((&k, &p), &v)| (k, (p, v))));
        }
    }
    out
}

pub fn distance(a: Pos, b: Pos) -> f64 {
    let d = [a.x - b.x, a.y - b.y, a.z - b.z].map(f64::from);
    d.iter().map(|c| c * c).sum::<f64>().sqrt()
}

/// Worst and average overlap of pairs that are not linked, in percent of the
/// smaller sphere of the pair. Every pair is compared: for small scenes, or
/// for big ones now and then.
pub fn overlap_percent(scene: &MixedScene, states: &BTreeMap<Key, State>) -> (f64, f64) {
    let linked: std::collections::HashSet<(Key, Key)> = scene.links.iter().map(|(_, l)| (l.a.min(l.b), l.a.max(l.b))).collect();
    let mut balls: Vec<(Pos, i32, Key)> = scene.balls.iter().map(|b| (states[&b.key].0, b.body.diameter, b.key)).collect();
    balls.sort_unstable_by_key(|b| (b.0.x, b.2));
    let biggest = balls.iter().map(|b| b.1).max().unwrap_or(0);
    let (mut worst, mut total, mut pairs) = (0.0f64, 0.0, 0u32);
    for (i, &(p, d, key)) in balls.iter().enumerate() {
        for &(q, e, other) in &balls[i + 1..] {
            if q.x - p.x > (d + biggest) / 2 {
                break;
            }
            let overlap = f64::from(d + e) / 2.0 - distance(p, q);
            if overlap > 0.0 && !linked.contains(&(key.min(other), key.max(other))) {
                let percent = 100.0 * overlap / f64::from(d.min(e));
                worst = worst.max(percent);
                total += percent;
                pairs += 1;
            }
        }
    }
    (worst, total / f64::from(pairs.max(1)))
}

/// A chain of `links` links, each `length` long, from the immovable sphere 0
/// at the origin along `direction` (a unit vector). The last sphere weighs
/// `ball` and is bigger than the others if it is heavier.
pub fn chain(links: u64, length: i32, ball: u32, direction: [f64; 3]) -> MixedScene {
    let mut scene = MixedScene::default();
    for n in 0..=links {
        let pos = direction.map(|c| (c * n as f64 * f64::from(length)).round() as i32);
        let (diameter, mass) = match n {
            0 => (length, SphereBody::IMMOVABLE),
            n if n == links && ball > 1 => (length * 3 / 2, ball),
            _ => (length * 9 / 10, 1),
        };
        scene.balls.push(Ball::new(n, pos, diameter, mass));
        if n > 0 {
            scene.link(Key(n - 1), Key(n), length);
        }
    }
    scene
}

/// Diameters in a mixed pile, small ones more often, and what each weighs:
/// stone is ten times as heavy as wood, so masses go from 1 to 1,280.
const SIZES: [(i32, u32); 8] = [(1_500, 1), (1_500, 10), (2_000, 2), (2_000, 24), (2_000, 2), (3_000, 8), (4_000, 190), (7_500, 1_280)];

/// `count` spheres of mixed sizes and masses, thrown at random into the box
/// `lo..hi` (limits on surfaces) layer by layer, none overlapping another.
pub fn mixed_pile(count: usize, lo: [i32; 3], hi: [i32; 2], seed: u64) -> MixedScene {
    let mut next = super::sand_scene::lcg(seed);
    let mut balls: Vec<Ball> = Vec::new();
    // Raised until the next sphere fits.
    let mut floor = lo[1];
    while balls.len() < count {
        // Big ones are rarer, but every pile has some of the heaviest.
        let drawn = (next(100) * next(100) / 1_250).min(7) as usize;
        let (d, mass) = SIZES[if balls.len() % 300 == 0 { 7 } else { drawn }];
        let placed = (0..60).find_map(|_| {
            let mut within = |lo: i32, hi: i32| lo + d / 2 + next((hi - lo - d).max(1) as u64) as i32;
            let pos = [within(lo[0], hi[0]), floor + d / 2 + next_height(d), within(lo[2], hi[1])];
            let free = balls.iter().rev().take(600).all(|b| {
                let apart = distance(Pos::at(pos), Pos::at(b.pos));
                apart >= f64::from(d + b.body.diameter) / 2.0
            });
            free.then_some(pos)
        });
        match placed {
            Some(pos) => balls.push(Ball::new(balls.len() as u64, pos, d, mass)),
            None => floor += 500,
        }
    }
    MixedScene::of(balls)
}

/// Small spheres start a little higher, so layers interlock.
fn next_height(diameter: i32) -> i32 {
    (8_000 - diameter) / 8
}

/// A row of touching spheres along x with very different sizes, each about
/// 1.3 times as heavy as the next (36,000 : 1 from end to end). A push gets
/// stronger on its way to the light end, so it stays visible a long way.
/// They are metres big, so that a step in one tick is far shorter than the
/// smallest. Returns the scene and the x of the gap before sphere `second`.
pub fn unequal_queue(count: u64, second: u64) -> (MixedScene, i32) {
    const SIZES: [i32; 5] = [200_000, 600_000, 300_000, 900_000, 160_000];
    let mut x = 0;
    let mut border = 0;
    let mut balls = Vec::new();
    for n in 0..count {
        let d = SIZES[(n % 5) as usize];
        if n == second {
            border = x;
        }
        let mass = 1 << (count - 1 - n);
        balls.push(Ball::new(n, [x + d / 2, 0, 0], d, mass));
        x += d;
    }
    (MixedScene::of(balls), border)
}

/// For `unequal_queue`: empty space with a margin that fits its sizes.
pub fn queue_space() -> SphereParams {
    SphereParams { diameter: 200_000, contact_margin: 50_000, ..empty_space() }
}

/// Nothing but the spheres: no gravity, no walls, no sleep, no damping.
pub fn empty_space() -> SphereParams {
    SphereParams {
        gravity: [0; 3],
        walls: latch_core::collision::BoxWalls::OPEN,
        linear_damping: 1.0,
        sleep: latch_core::collision::SleepParams::OFF,
        ..super::sand_scene::params(super::sand_scene::DIAMETER)
    }
}

/// A box `2·half_x` wide and `2·half_z` deep, in surface coordinates.
pub fn boxed(half_x: i32, half_z: i32) -> SphereParams {
    let mut params = super::sand_scene::params(half_x);
    (params.walls.min[2], params.walls.max[2]) = (-half_z + 1_000, half_z - 1_000);
    params
}

/// Spheres in `unequal_queue`, and the first one of the second server.
pub const QUEUE: (u64, u64) = (26, 14);

/// Spheres on each side of x = 0 in `in_turn`.
pub const IN_TURN: i32 = 16;

/// A row of touching spheres along x, heavy and light in turn (8,000 wide,
/// mass 1,000; 2,000 wide, mass 1), `half` of them on each side of x = 0.
pub fn in_turn(half: i32) -> MixedScene {
    let ball = |n: i32| {
        let heavy = n.rem_euclid(2) == 0;
        let x = n.div_euclid(2) * 10_000 + if heavy { 4_000 } else { 9_000 };
        Ball::new((n + half) as u64, [x, 0, 0], if heavy { 8_000 } else { 2_000 }, if heavy { 1_000 } else { 1 })
    };
    MixedScene::of((-half..half).map(ball).collect())
}

/// Some heavy sphere is pushed every 50 ticks, to and fro, hardest the one
/// ten before the border.
pub fn in_turn_inputs(tick: u64) -> latch_core::scheduler::TickInputs {
    let mut inputs = latch_core::scheduler::TickInputs::new();
    if tick % 50 == 0 {
        let n = tick / 50;
        let speed = if n % 2 == 0 { 3_000 } else { -3_000 };
        inputs.set(Key((n * 6 + IN_TURN as u64 - 10) % (2 * IN_TURN as u64)), Vel { x: speed, ..Vel::ZERO });
    }
    inputs
}

/// What drives `unequal_queue`: at first the sphere ten before the border is
/// pushed toward it, then every 40 ticks some sphere, to and fro.
pub fn queue_inputs(tick: u64) -> latch_core::scheduler::TickInputs {
    let mut inputs = latch_core::scheduler::TickInputs::new();
    if tick % 40 == 0 {
        let n = tick / 40;
        let speed = if n % 2 == 0 { 20_000 } else { -20_000 };
        inputs.set(Key((n * 17 + QUEUE.1 - 10) % QUEUE.0), Vel { x: speed, ..Vel::ZERO });
    }
    inputs
}

/// A chain of 24 links lying on a bed of sand 80 grains wide, its heavy
/// ball (mass 100, sphere `PULLED`) at the left. Grains of mixed size.
pub fn chain_on_sand() -> MixedScene {
    let mut scene = mixed_pile(900, [-80_000, 0, -5_000], [80_000, 5_000], 5);
    let top = scene.balls.iter().map(|b| b.pos[1] + b.body.diameter / 2).max().unwrap();
    let first = PULLED.0;
    for n in 0..=24 {
        let (diameter, mass) = if n == 0 { (5_000, 100) } else { (2_700, 5) };
        scene.balls.push(Ball::new(first + n, [-60_000 + 3_000 * n as i32 - 2_000 * i32::from(n == 0), top + 3_000, 0], diameter, mass));
        if n > 0 {
            scene.link(Key(first + n - 1), Key(first + n), if n == 1 { 5_000 } else { 3_000 });
        }
    }
    scene
}

pub const PULLED: Key = Key(1 << 20);
/// The pulled ball's speed, and the ticks it waits before and after.
pub fn pull_inputs(tick: u64) -> latch_core::scheduler::TickInputs {
    let mut inputs = latch_core::scheduler::TickInputs::new();
    if (80..380).contains(&tick) {
        inputs.set(PULLED, Vel { x: 400, ..Vel::ZERO });
    }
    inputs
}

/// Kinetic plus potential energy of the movable spheres, potential counted
/// from where a hanging chain has its spheres.
pub fn chain_energy(run: &MixedRun, gravity: i16) -> f64 {
    let states = run.states();
    let mut hangs = 0.0;
    let mut energy = 0.0;
    for (n, b) in run.scene.balls.iter().enumerate().skip(1) {
        hangs -= f64::from(run.scene.links[n - 1].1.length);
        let (p, v) = states[&b.key];
        let speed_sq: f64 = [v.x, v.y, v.z].iter().map(|&c| f64::from(c).powi(2)).sum();
        energy += f64::from(b.body.mass) * (0.5 * speed_sq + f64::from(-gravity) * (f64::from(p.y) - hangs));
    }
    energy
}
