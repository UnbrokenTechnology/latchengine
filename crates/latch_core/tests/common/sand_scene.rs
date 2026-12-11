//! Sand grains like poc4: components, contact model, spawning, gravity, hash.

use latch_core::collision::{DiscParams, GrainComponents, GrainMotion};
use latch_core::define_component;
use latch_core::ecs::{Component, PageBudget, World};
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
}
define_component!(Pos, 8_001, "ResolverTestPos");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Vel {
    pub x: i16,
    pub y: i16,
}
define_component!(Vel, 8_002, "ResolverTestVel");

pub struct Sand;

impl GrainComponents for Sand {
    type Position = Pos;
    type Velocity = Vel;

    fn load(p: Pos, v: Vel) -> GrainMotion {
        GrainMotion { pos: [p.x, p.y], vel: [v.x, v.y] }
    }

    fn store(m: GrainMotion) -> (Pos, Vel) {
        (Pos { x: m.pos[0], y: m.pos[1] }, Vel { x: m.vel[0], y: m.vel[1] })
    }
}

pub const DIAMETER: i32 = 2_000;
pub const GRAVITY: i16 = -50;

/// poc4's contact constants, with walls at `±half_width` and the floor at
/// y = 0 (bounds apply to grain centres, so they are one radius inside).
pub fn params(half_width: i32) -> DiscParams {
    DiscParams {
        diameter: DIAMETER,
        min_x: -half_width + DIAMETER / 2,
        max_x: half_width - DIAMETER / 2,
        floor_y: DIAMETER / 2,
        linear_damping: 0.96,
        tangent_friction: 0.2,
        axis_jitter_epsilon: 0.000_1,
        axis_jitter_push: 1.0,
    }
}

/// A world whose pages hold `rows_per_page` rows of (id, Pos, Vel) = 16 bytes.
pub fn world_with_rows_per_page(rows_per_page: usize) -> World {
    let bytes = NonZeroUsize::new(rows_per_page * 16).unwrap();
    World::with_page_budget(PageBudget::with_l2_bytes(bytes))
}

/// `count` grains on a square lattice `cols` wide with spacing `spacing`,
/// spawned in a fixed shuffled order (rows mixed, as after grains move).
/// Returns the half width of a box with room for every column at one
/// diameter apart, so the overlap can be removed completely.
pub fn spawn_lattice(world: &mut World, count: usize, cols: usize, spacing: i32) -> i32 {
    let mut order: Vec<usize> = (0..count).collect();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for i in (1..order.len()).rev() {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        order.swap(i, ((seed >> 33) as usize) % (i + 1));
    }
    let lattice_half = (cols as i32 * spacing) / 2;
    for i in order {
        let (row, col) = ((i / cols) as i32, (i % cols) as i32);
        let pos = Pos { x: -lattice_half + spacing / 2 + col * spacing, y: DIAMETER / 2 + row * spacing };
        latch_core::spawn!(world, pos, Vel { x: 0, y: 0 });
    }
    (cols as i32 + 1) * DIAMETER / 2
}

/// `count` grains on a lattice of one diameter, each moved by a fixed
/// pseudo-random offset of up to `jitter` units per axis, spawned in a
/// shuffled order. Overlaps are random and local, so a solver can remove
/// them. Returns the half width of a box with room to spare.
pub fn spawn_jittered(world: &mut World, count: usize, cols: usize, jitter: i32) -> i32 {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |bound: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % bound
    };
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, next(i as u64 + 1) as usize);
    }
    let half_width = (cols as i32 + 2) * DIAMETER / 2;
    let span = 2 * jitter as u64 + 1;
    for i in order {
        let (row, col) = ((i / cols) as i32, (i % cols) as i32);
        let dx = next(span) as i32 - jitter;
        let dy = next(span) as i32 - jitter;
        let x = -half_width + 2 * DIAMETER + col * DIAMETER + dx;
        let y = DIAMETER + row * DIAMETER + dy;
        latch_core::spawn!(world, Pos { x, y }, Vel { x: 0, y: 0 });
    }
    half_width
}

/// poc4's movement step: gravity, integrate, clamp to walls and floor.
/// Reads the current buffer, writes the next one, page by page.
pub fn gravity_step(world: &mut World, params: &DiscParams) {
    let ids = [Pos::id(), Vel::id()];
    world.for_each(&ids, |storage| {
        let pages = storage.column(Pos::id()).unwrap().page_count();
        for page in 0..pages {
            let range = storage.column(Pos::id()).unwrap().page_range(page);
            let (pos_col, vel_col) = storage.columns_mut_pair(Pos::id(), Vel::id()).unwrap();
            let (pos_r, pos_w) = pos_col.slice_rw_typed::<Pos>(range.clone()).unwrap();
            let (vel_r, vel_w) = vel_col.slice_rw_typed::<Vel>(range).unwrap();
            for i in 0..pos_r.len() {
                let limit = params.diameter - 1;
                let vy = (i32::from(vel_r[i].y) + i32::from(GRAVITY)).clamp(-limit, limit);
                let vx = i32::from(vel_r[i].x);
                let mut x = pos_r[i].x + vx;
                let mut y = pos_r[i].y + vy;
                let (mut vx, mut vy) = (vx, vy);
                if x < params.min_x || x > params.max_x {
                    x = x.clamp(params.min_x, params.max_x);
                    vx = 0;
                }
                if y < params.floor_y {
                    y = params.floor_y;
                    vy = vy.max(0);
                }
                pos_w[i] = Pos { x, y };
                vel_w[i] = Vel { x: vx as i16, y: vy as i16 };
            }
        }
    });
    world.swap_buffers();
}

/// FNV-1a over every row's id, position and velocity in the current buffer,
/// in row order.
pub fn state_hash(world: &World) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for &arch in world.archetypes_with(Pos::id()) {
        let storage = world.storage(arch).unwrap();
        let ids = storage.entity_id_pages().unwrap();
        let pos = storage.column(Pos::id()).unwrap().pages_read_typed::<Pos>().unwrap();
        let vel = storage.column(Vel::id()).unwrap().pages_read_typed::<Vel>().unwrap();
        for page in 0..pos.pages().len() {
            for i in 0..pos.pages()[page].len() {
                let (p, v) = (pos.pages()[page][i], vel.pages()[page][i]);
                eat(&ids.pages()[page][i].to_le_bytes());
                eat(&p.x.to_le_bytes());
                eat(&p.y.to_le_bytes());
                eat(&v.x.to_le_bytes());
                eat(&v.y.to_le_bytes());
            }
        }
    }
    hash
}

/// Every grain's state keyed by entity id, for comparing worlds whose rows differ.
pub fn states_by_entity(world: &World) -> Vec<(u32, Pos, Vel)> {
    let mut out = Vec::new();
    for &arch in world.archetypes_with(Pos::id()) {
        let storage = world.storage(arch).unwrap();
        let ids = storage.entity_id_pages().unwrap();
        let pos = storage.column(Pos::id()).unwrap().pages_read_typed::<Pos>().unwrap();
        let vel = storage.column(Vel::id()).unwrap().pages_read_typed::<Vel>().unwrap();
        for page in 0..pos.pages().len() {
            for i in 0..pos.pages()[page].len() {
                out.push((ids.pages()[page][i], pos.pages()[page][i], vel.pages()[page][i]));
            }
        }
    }
    out.sort_by_key(|s| s.0);
    out
}
