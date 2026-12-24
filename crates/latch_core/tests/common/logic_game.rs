//! A small game-logic scene for the scheduler tests: walkers steered by
//! inputs, some firing bullets that expire, health regenerating with seeded
//! randomness, and tethers: a relation entity linking two walkers, which
//! pulls them together and breaks when strained too long.

use latch_core::define_component;
use latch_core::ecs::{EntityBuilder, PageBudget};
use latch_core::scheduler::{AccessError, Key, Schedule, Simulation, System, TickInputs};
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
}
define_component!(Pos, 8_101, "LogicPos");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Vel {
    pub x: i32,
    pub y: i32,
}
define_component!(Vel, 8_102, "LogicVel");

/// Set by inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Thrust {
    pub x: i32,
    pub y: i32,
}
define_component!(Thrust, 8_103, "LogicThrust");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Health {
    pub hp: i32,
    pub max: i32,
}
define_component!(Health, 8_104, "LogicHealth");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Spawner {
    pub period: i32,
    pub timer: i32,
}
define_component!(Spawner, 8_105, "LogicSpawner");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Bullet {
    pub ttl: i32,
}
define_component!(Bullet, 8_106, "LogicBullet");

/// The relation: an entity of its own, linking walkers `a` and `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Link {
    pub a: u64,
    pub b: u64,
    pub rest: i32,
    pub strain: i32,
}
define_component!(Link, 8_107, "LogicLink");

/// Pull on endpoint `a` this tick (`b` gets the opposite).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct LinkForce {
    pub x: i32,
    pub y: i32,
}
define_component!(LinkForce, 8_108, "LogicLinkForce");

/// On a walker: the key of its link entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Tether {
    pub link: u64,
}
define_component!(Tether, 8_109, "LogicTether");

latch_core::define_random_stream!(FireRolls, 1);
latch_core::define_random_stream!(RegenRolls, 2);

pub const HALF_WIDTH: i32 = 20_000;
pub const STRAIN_LIMIT: i32 = 4_000;

/// Endpoints read the link's pull of the previous tick (the link system
/// runs after them in the order, so they see the start of the tick).
fn tether() -> System {
    System::new("tether")
        .reads::<Tether>()
        .writes::<Vel>()
        .looks_up::<Link>()
        .looks_up::<LinkForce>()
        .each(|c| {
            let keys = c.keys()?;
            let tethers = c.read::<Tether>()?;
            let vel = c.write::<Vel>()?;
            for i in 0..c.len() {
                let link = Key(tethers[i].link);
                let (Some(l), Some(f)) = (c.lookup::<Link>(link)?, c.lookup::<LinkForce>(link)?)
                else {
                    continue;
                };
                let sign = if keys[i].0 == l.a {
                    1
                } else if keys[i].0 == l.b {
                    -1
                } else {
                    0
                };
                vel[i].x += sign * f.x;
                vel[i].y += sign * f.y;
            }
            Ok(())
        })
}

/// The relation's owner computes the pull from both endpoints (one may be
/// a border copy) and decides alone when the link breaks.
fn link_force() -> System {
    System::new("link_force")
        .writes::<Link>()
        .writes::<LinkForce>()
        .looks_up::<Pos>()
        .each(|c| {
            let links = c.write::<Link>()?;
            let forces = c.write::<LinkForce>()?;
            for i in 0..c.len() {
                let (pa, pb) = (
                    c.lookup::<Pos>(Key(links[i].a))?,
                    c.lookup::<Pos>(Key(links[i].b))?,
                );
                let (Some(pa), Some(pb)) = (pa, pb) else {
                    c.despawn(i)?; // an endpoint is gone
                    continue;
                };
                let (dx, dy) = (pb.x - pa.x, pb.y - pa.y);
                let len = dx.abs() + dy.abs();
                let stretch = len - links[i].rest;
                if stretch > 0 && len > 0 {
                    forces[i] = LinkForce {
                        x: dx * stretch.min(4_000) / (len * 64),
                        y: dy * stretch.min(4_000) / (len * 64),
                    };
                    links[i].strain += stretch / 64;
                } else {
                    forces[i] = LinkForce { x: 0, y: 0 };
                    links[i].strain = (links[i].strain - 8).max(0);
                }
                if links[i].strain > STRAIN_LIMIT {
                    c.despawn(i)?;
                }
            }
            Ok(())
        })
}

fn fire() -> System {
    System::new("fire")
        .reads::<Pos>()
        .writes::<Spawner>()
        .rolls::<FireRolls>()
        .each(|c| {
            let keys = c.keys()?;
            let pos = c.read::<Pos>()?;
            let spawners = c.write::<Spawner>()?;
            let rolls = c.rolls::<FireRolls>()?;
            for i in 0..c.len() {
                spawners[i].timer -= 1;
                if spawners[i].timer > 0 {
                    continue;
                }
                spawners[i].timer = spawners[i].period;
                let r = rolls.of(keys[i]).next_u64();
                let vel = Vel {
                    x: (r % 401) as i32 - 200,
                    y: ((r >> 16) % 401) as i32 - 200,
                };
                let ttl = 20 + ((r >> 32) % 40) as i32;
                let bullet = EntityBuilder::new()
                    .with(pos[i])
                    .with(vel)
                    .with(Bullet { ttl });
                c.spawn(Key::derive(keys[i], c.info().tick, 0), bullet)?;
            }
            Ok(())
        })
}

fn age() -> System {
    System::new("age").writes::<Bullet>().each(|c| {
        let bullets = c.write::<Bullet>()?;
        for (i, b) in bullets.iter_mut().enumerate() {
            b.ttl -= 1;
            if b.ttl <= 0 {
                c.despawn(i)?;
            }
        }
        Ok(())
    })
}

fn regen() -> System {
    System::new("regen")
        .writes::<Health>()
        .rolls::<RegenRolls>()
        .each(|c| {
            let keys = c.keys()?;
            let health = c.write::<Health>()?;
            let rolls = c.rolls::<RegenRolls>()?;
            for i in 0..c.len() {
                let r = rolls.of(keys[i]).next_u64();
                let h = &mut health[i];
                h.hp = (h.hp + (r % 5) as i32 - 2).clamp(0, h.max);
            }
            Ok(())
        })
}

fn steer() -> System {
    System::new("steer")
        .reads::<Thrust>()
        .reads::<Pos>()
        .writes::<Vel>()
        .each(|c| {
            let (thrust, pos, vel) = (c.read::<Thrust>()?, c.read::<Pos>()?, c.write::<Vel>()?);
            for i in 0..c.len() {
                let v = &mut vel[i];
                v.x += thrust[i].x - v.x / 16;
                v.y += thrust[i].y - v.y / 16;
                if (pos[i].x >= HALF_WIDTH && v.x > 0) || (pos[i].x <= -HALF_WIDTH && v.x < 0) {
                    v.x = -v.x;
                }
                if (pos[i].y >= HALF_WIDTH && v.y > 0) || (pos[i].y <= -HALF_WIDTH && v.y < 0) {
                    v.y = -v.y;
                }
            }
            Ok(())
        })
}

fn movement() -> System {
    System::new("move")
        .reads::<Vel>()
        .writes::<Pos>()
        .each(|c| {
            let (vel, pos) = (c.read::<Vel>()?, c.write::<Pos>()?);
            for (p, v) in pos.iter_mut().zip(vel) {
                p.x += v.x;
                p.y += v.y;
            }
            Ok(())
        })
}

/// A system that reads what it did not declare (for the error test).
pub fn sneaky() -> System {
    System::new("sneaky").writes::<Vel>().each(|c| {
        let _ = c.read::<Pos>()?;
        Ok::<(), AccessError>(())
    })
}

pub fn systems() -> Vec<System> {
    vec![
        tether(),
        link_force(),
        fire(),
        age(),
        regen(),
        steer(),
        movement(),
    ]
}

pub fn schedule() -> Schedule {
    Schedule::build(systems()).expect("game schedule")
}

/// Pages of `rows` rows for the widest archetype (small pages: many pages).
pub fn small_pages(rows: usize) -> PageBudget {
    PageBudget::with_l2_bytes(NonZeroUsize::new(rows * 64).unwrap())
}

/// A fixed pseudo-random sequence (LCG), `next(bound)` in `0..bound`.
pub fn lcg(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |bound| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % bound
    }
}

pub fn walker_key(i: usize) -> Key {
    Key(1_000 + i as u64)
}

pub fn link_key(n: usize) -> Key {
    Key(900_000 + n as u64)
}

/// Every entity of the scene, as (key, builder), in a fixed order.
/// Walkers are spread over the world; every 8th fires; pairs of walkers on
/// opposite sides of x = 0 are tethered.
pub fn scene(walkers: usize, tethers: usize) -> Vec<(Key, EntityBuilder)> {
    let mut next = lcg(0x5EED);
    let mut out = Vec::new();
    let tethered = 2 * tethers;
    for i in 0..walkers {
        let mut pos = Pos {
            x: next(2 * HALF_WIDTH as u64) as i32 - HALF_WIDTH,
            y: next(2 * HALF_WIDTH as u64) as i32 - HALF_WIDTH,
        };
        if i < tethered {
            // Pair 2n / 2n+1: one just left of the border, one just right.
            pos.x = if i % 2 == 0 {
                -300 - (i as i32) * 40
            } else {
                300 + (i as i32) * 40
            };
        }
        let vel = Vel {
            x: next(161) as i32 - 80,
            y: next(161) as i32 - 80,
        };
        let mut b = EntityBuilder::new()
            .with(pos)
            .with(vel)
            .with(Thrust { x: 0, y: 0 })
            .with(Health { hp: 50, max: 100 });
        if i % 8 == 3 {
            b = b.with(Spawner {
                period: 7 + (i % 5) as i32,
                timer: (i % 7) as i32 + 1,
            });
        }
        if i < tethered {
            b = b.with(Tether {
                link: link_key(i / 2).0,
            });
        }
        out.push((walker_key(i), b));
    }
    for n in 0..tethers {
        let link = Link {
            a: walker_key(2 * n).0,
            b: walker_key(2 * n + 1).0,
            rest: 400,
            strain: 0,
        };
        out.push((
            link_key(n),
            EntityBuilder::new()
                .with(link)
                .with(LinkForce { x: 0, y: 0 }),
        ));
    }
    out
}

/// `items` in a fixed shuffled order.
pub fn shuffle<T>(mut items: Vec<T>, seed: u64) -> Vec<T> {
    let mut next = lcg(seed);
    for i in (1..items.len()).rev() {
        items.swap(i, next(i as u64 + 1) as usize);
    }
    items
}

/// Inputs of tick `t`: a seventh of the walkers change thrust each tick.
pub fn inputs(t: u64, walkers: usize) -> TickInputs {
    let mut inputs = TickInputs::new();
    for i in (0..walkers).filter(|i| (*i as u64 + t).is_multiple_of(7)) {
        let h = (i as u64)
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add(t.wrapping_mul(0x85EB_CA6B));
        let thrust = Thrust {
            x: (h % 17) as i32 - 8,
            y: ((h >> 8) % 17) as i32 - 8,
        };
        inputs.set(walker_key(i), thrust);
    }
    inputs
}

/// A simulation with the scene spawned in `order` (natural or shuffled),
/// after spawning and despawning `churn` throwaway entities so entity slots
/// are reused in a different pattern.
pub fn build(scene: Vec<(Key, EntityBuilder)>, budget: PageBudget, churn: usize) -> Simulation {
    let mut sim = Simulation::with_page_budget(schedule(), 0xC0FFEE, budget);
    for j in 0..churn {
        sim.spawn(
            Key(u64::MAX - j as u64),
            EntityBuilder::new().with(Bullet { ttl: 1 }),
        )
        .unwrap();
    }
    for j in (0..churn).filter(|j| j % 3 != 1) {
        sim.despawn(Key(u64::MAX - j as u64)).unwrap();
    }
    for (key, builder) in scene {
        sim.spawn(key, builder).unwrap();
    }
    for j in (0..churn).filter(|j| j % 3 == 1) {
        sim.despawn(Key(u64::MAX - j as u64)).unwrap();
    }
    sim
}
