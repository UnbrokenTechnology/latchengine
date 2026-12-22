//! The benchmark scenes. Each is a list of spheres (and links) with the
//! model they run in; see `docs/perf/README.md` for what each stands for.

use crate::common::mixed_scene::{boxed, mixed_pile};
use crate::common::sand_scene::{lcg, params_sized, shuffled, Pos, Vel, DIAMETER};
use latch_core::collision::{DistanceLink, SleepParams, SphereBody, SphereParams};
use latch_core::ecs::{Component, World};
use latch_core::scheduler::Key;
use latch_core::spawn;

/// One sphere. `body: None` is the model's usual sphere (mass 1), which the
/// default solver can run too.
#[derive(Clone, Copy)]
pub struct Item {
    pub key: Key,
    pub pos: Pos,
    pub vel: Vel,
    pub body: Option<SphereBody>,
}

#[derive(Clone)]
pub struct Scene {
    pub name: &'static str,
    pub items: Vec<Item>,
    pub links: Vec<(Key, DistanceLink)>,
    pub params: SphereParams,
    /// Ticks to run before measuring.
    pub warm: usize,
    /// Keep warming (up to `warm` ticks) until this share sleeps.
    pub until_asleep: Option<f64>,
}

/// The order rows are created in. Rows are solver indices, so this is the
/// memory order of the solver's arrays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    /// Mixed, as after entities came and went.
    Shuffled,
    /// Neighbours in space are neighbours in memory (cells of two diameters).
    Spatial,
}

pub const NAMES: [&str; 6] = ["pile", "mixed", "slide", "logs", "sparse", "strewn"];

pub fn build(name: &str, n: usize) -> Scene {
    match name {
        "pile" => pile(n),
        "mixed" => mixed(n),
        "slide" => slide(n),
        "logs" => logs(n),
        "sparse" => sparse(n),
        "strewn" => strewn(n),
        other => panic!("unknown scene {other}; scenes: {NAMES:?}"),
    }
}

/// The smallest `r` with `r^power >= n`: sizes come from whole numbers
/// only, so every machine builds the same scene.
fn root(n: usize, power: u32) -> usize {
    (1usize..).find(|r| r.pow(power) >= n).unwrap()
}

/// The whole part of the square root of `n`.
fn sqrt_floor(n: usize) -> usize {
    root(n + 1, 2) - 1
}

fn vel(x: i64, y: i64, z: i64, rest: u16) -> Vel {
    let mut v = Vel::ZERO;
    (v.x, v.y, v.z, v.rest) = (x as i16, y as i16, z as i16, rest);
    v
}

fn plain(key: usize, pos: [i32; 3], vel: Vel) -> Item {
    Item {
        key: Key(key as u64),
        pos: Pos::at(pos),
        vel,
        body: None,
    }
}

impl Scene {
    pub fn plain(&self) -> bool {
        self.links.is_empty() && self.items.iter().all(|i| i.body.is_none())
    }

    /// The indices of `items` in the order their rows are created.
    pub fn row_order(&self, order: Order) -> Vec<usize> {
        match order {
            Order::Shuffled => shuffled(self.items.len(), 1),
            Order::Spatial => {
                let cell = 2 * DIAMETER;
                let at = |i: &Item| {
                    [
                        i.pos.y.div_euclid(cell),
                        i.pos.z.div_euclid(cell),
                        i.pos.x.div_euclid(cell),
                    ]
                };
                let mut rows: Vec<usize> = (0..self.items.len()).collect();
                rows.sort_by_key(|&i| (at(&self.items[i]), self.items[i].key));
                rows
            }
        }
    }

    pub fn world(&self, order: Order) -> World {
        let mut world = World::new();
        for i in self.row_order(order) {
            let item = self.items[i];
            match item.body {
                Some(body) => spawn!(world, item.key, item.pos, item.vel, body),
                None => spawn!(world, item.key, item.pos, item.vel),
            };
        }
        for &(key, link) in &self.links {
            spawn!(world, key, link);
        }
        world
    }

    /// Take the spheres' state from `world` (after warming up).
    pub fn capture(&mut self, world: &World) {
        let mut states = std::collections::BTreeMap::new();
        for &archetype in world.archetypes_with(Pos::id()) {
            let storage = world.storage(archetype).unwrap();
            let keys = storage
                .column(Key::id())
                .unwrap()
                .pages_read_typed::<Key>()
                .unwrap();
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
            for ((keys, pos), vel) in keys.pages().iter().zip(pos.pages()).zip(vel.pages()) {
                states.extend(
                    keys.iter()
                        .zip(*pos)
                        .zip(*vel)
                        .map(|((&k, &p), &v)| (k, (p, v))),
                );
            }
        }
        for item in &mut self.items {
            (item.pos, item.vel) = states[&item.key];
        }
    }
}

/// FNV-1a over every sphere's key, position, velocity and rest counter, by
/// key, and the spheres' average speed in units per tick (to see that a
/// scene is doing what its name says).
pub fn state_hash(world: &World) -> (u64, f64) {
    let mut probe = Scene {
        name: "",
        items: Vec::new(),
        links: Vec::new(),
        params: params_sized(DIAMETER, 0),
        warm: 0,
        until_asleep: None,
    };
    for &archetype in world.archetypes_with(Pos::id()) {
        let storage = world.storage(archetype).unwrap();
        let keys = storage
            .column(Key::id())
            .unwrap()
            .pages_read_typed::<Key>()
            .unwrap();
        for keys in keys.pages() {
            probe.items.extend(keys.iter().map(|&key| Item {
                key,
                pos: Pos::at([0; 3]),
                vel: Vel::ZERO,
                body: None,
            }));
        }
    }
    probe.capture(world);
    probe.items.sort_by_key(|i| i.key);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for i in &probe.items {
        eat(&i.key.0.to_le_bytes());
        [i.pos.x, i.pos.y, i.pos.z]
            .iter()
            .for_each(|c| eat(&c.to_le_bytes()));
        [i.vel.x, i.vel.y, i.vel.z]
            .iter()
            .for_each(|c| eat(&c.to_le_bytes()));
        eat(&i.vel.rest.to_le_bytes());
    }
    let speed = |i: &Item| {
        [i.vel.x, i.vel.y, i.vel.z]
            .iter()
            .map(|&c| f64::from(c).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    (
        hash,
        probe.items.iter().map(speed).sum::<f64>() / probe.items.len().max(1) as f64,
    )
}

/// Equal grains poured into a box about twice as wide as it is deep, left
/// to settle with sleeping on.
fn pile(n: usize) -> Scene {
    let cols = root(2 * n, 3).max(2);
    let half = (cols as i32 + 2) * DIAMETER / 2;
    let mut next = lcg(0x9E37_79B9_7F4A_7C15);
    let mut offset = || next(401) as i32 - 200;
    let at = |k: usize| (2 * k as i32 + 1 - cols as i32) * DIAMETER / 2;
    let items = (0..n)
        .map(|i| {
            let (layer, rest) = (i / (cols * cols), i % (cols * cols));
            let pos = [
                at(rest % cols) + offset(),
                (layer as i32 + 1) * DIAMETER + offset(),
                at(rest / cols) + offset(),
            ];
            plain(i, pos, Vel::ZERO)
        })
        .collect();
    Scene {
        name: "pile",
        items,
        links: Vec::new(),
        params: params_sized(DIAMETER, half),
        warm: 1_500,
        until_asleep: Some(0.995),
    }
}

/// The scene of `tests/order_free_cost.rs` (20,000 spheres of eight sizes,
/// masses 1 to 1,280, falling into a box, sleeping off, measured after 150
/// ticks); at other counts the box keeps the same depth of spheres.
fn mixed(n: usize) -> Scene {
    let half = (sqrt_floor(n * 180_000) as i32).max(12_000);
    let pile = mixed_pile(n, [-half, 0, -half], [half, half], 1);
    let params = SphereParams {
        sleep: SleepParams::OFF,
        ..boxed(half, half)
    };
    let items = pile
        .balls
        .iter()
        .map(|b| Item {
            key: b.key,
            pos: Pos::at(b.pos),
            vel: Vel::ZERO,
            body: Some(b.body),
        })
        .collect();
    Scene {
        name: "mixed",
        items,
        links: Vec::new(),
        params,
        warm: 150,
        until_asleep: None,
    }
}

/// A floor tilted about z: gravity (50 units per tick²) turned instead of
/// the floor, by 30° and by 20°.
const SLOPE_30: [i16; 3] = [25, -43, 0];
const SLOPE_20: [i16; 3] = [17, -47, 0];

/// A channel along +x, `length` long and `2 * half_z` wide, in surface coordinates.
fn channel(length: i32, half_z: i32, gravity: [i16; 3]) -> SphereParams {
    let mut params = params_sized(DIAMETER, half_z);
    let r = DIAMETER / 2;
    (params.walls.min, params.walls.max) =
        ([r, r, -half_z + r], [length - r, i32::MAX, half_z - r]);
    params.gravity = gravity;
    params
}

/// Rock slide: the mixed rocks heaped at the top of a 30° slope, let go.
/// Measured while the sheet of rocks is under way.
fn slide(n: usize) -> Scene {
    let side = (sqrt_floor(n * 720_000) as i32).max(16_000);
    let rocks = mixed_pile(n, [0, 0, -side / 2], [side, side / 2], 2);
    let items = rocks
        .balls
        .iter()
        .map(|b| Item {
            key: b.key,
            pos: Pos::at(b.pos),
            vel: Vel::ZERO,
            body: Some(b.body),
        })
        .collect();
    Scene {
        name: "slide",
        items,
        links: Vec::new(),
        params: channel(side * 8, side / 2, SLOPE_30),
        warm: 100,
        until_asleep: None,
    }
}

/// Rolling logs: two thirds of the spheres are "logs" (four linked spheres
/// of 4,000 units and mass 190 each, lying across a 20° slope, stacked three
/// high), the rest light grains strewn over the slope below them. The engine
/// has no capsules and no rotation yet, so a log can bend at its joints.
fn logs(n: usize) -> Scene {
    const PER_LOG: usize = 4;
    const WIDE: i32 = 4_000;
    let count = (n * 2 / 3 / PER_LOG).max(1);
    let racks = (1usize..).find(|r| r * r * 113 >= count * 10).unwrap();
    let columns = count.div_ceil(3 * racks);
    let rack = PER_LOG as i32 * WIDE + 1_000;
    let half_z = racks as i32 * rack / 2 + 500;
    let top = columns as i32 * 4_500 + 2_500;
    let (mut items, mut links) = (Vec::new(), Vec::new());
    for log in 0..count {
        let (layer, rest) = (log / (columns * racks), log % (columns * racks));
        let (column, in_rack) = (rest % columns, rest / columns);
        for k in 0..PER_LOG {
            let key = Key(items.len() as u64);
            let pos = [
                2_500 + column as i32 * 4_500,
                2_200 + layer as i32 * 4_400,
                -half_z + 2_750 + in_rack as i32 * rack + k as i32 * WIDE,
            ];
            items.push(Item {
                key,
                pos: Pos::at(pos),
                vel: Vel::ZERO,
                body: Some(SphereBody {
                    diameter: WIDE,
                    mass: 190,
                }),
            });
            if k > 0 {
                links.push((
                    Key((1 << 32) + links.len() as u64),
                    DistanceLink::new(Key(key.0 - 1), key, WIDE as u32),
                ));
            }
        }
    }
    let grains = n.saturating_sub(items.len());
    let across = ((2 * half_z - 2_000) / 6_000).max(1) as usize;
    let mut next = lcg(11);
    for g in 0..grains {
        let pos = [
            top + 3_000 + (g / across) as i32 * 6_000 + next(2_001) as i32,
            DIAMETER / 2,
            -half_z + 2_000 + (g % across) as i32 * 6_000 + next(2_001) as i32,
        ];
        items.push(plain(items.len(), pos, Vel::ZERO));
    }
    let length = top + 3_000 + (grains / across + 2) as i32 * 6_000 + top;
    Scene {
        name: "logs",
        items,
        links,
        params: channel(length, half_z, SLOPE_20),
        warm: 60,
        until_asleep: None,
    }
}

/// Scattered bodies, all moving, hardly ever touching: eight diameters
/// apart in a closed box without gravity.
fn sparse(n: usize) -> Scene {
    let side = root(n, 3);
    let step = 8 * DIAMETER;
    let half = side as i32 * step / 2 + step / 2;
    let mut params = params_sized(DIAMETER, half);
    params.gravity = [0; 3];
    (params.walls.min[1], params.walls.max[1]) = (-half + DIAMETER / 2, half - DIAMETER / 2);
    let mut next = lcg(5);
    let items = (0..n)
        .map(|i| {
            let cell = [i % side, i / (side * side), i / side % side];
            let pos = cell
                .map(|c| (2 * c as i32 + 1 - side as i32) * step / 2 + next(8_001) as i32 - 4_000);
            let speed = [0; 3].map(|_| next(301) as i64 - 150);
            plain(i, pos, vel(speed[0], speed[1], speed[2], 0))
        })
        .collect();
    Scene {
        name: "sparse",
        items,
        links: Vec::new(),
        params,
        warm: 10,
        until_asleep: None,
    }
}

/// Things lying about: bodies asleep on the floor three diameters apart,
/// one in twenty sliding among them.
fn strewn(n: usize) -> Scene {
    let side = root(n, 2);
    let step = 3 * DIAMETER;
    let half = side as i32 * step / 2 + step;
    let params = params_sized(DIAMETER, half);
    let mut next = lcg(9);
    let items = (0..n)
        .map(|i| {
            let at = |k: usize| (2 * k as i32 + 1 - side as i32) * step / 2;
            let pos = [
                at(i % side) + next(3_001) as i32 - 1_500,
                DIAMETER / 2,
                at(i / side) + next(3_001) as i32 - 1_500,
            ];
            let moving = i % 20 == 0;
            let speed = if moving {
                [next(401) as i64 - 200, next(401) as i64 - 200]
            } else {
                [0, 0]
            };
            plain(
                i,
                pos,
                vel(
                    speed[0],
                    0,
                    speed[1],
                    if moving { 0 } else { params.sleep.ticks },
                ),
            )
        })
        .collect();
    Scene {
        name: "strewn",
        items,
        links: Vec::new(),
        params,
        warm: 5,
        until_asleep: None,
    }
}
