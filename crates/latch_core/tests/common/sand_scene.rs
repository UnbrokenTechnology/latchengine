//! Sand grains like poc4, in 3D: components, contact model, spawning,
//! movement, hash.

use latch_core::collision::{BoxWalls, GrainComponents, GrainMotion, SphereParams};
use latch_core::define_component;
use latch_core::ecs::{Component, PageBudget, World};
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
define_component!(Pos, 8_001, "ResolverTestPos");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Vel {
    pub x: i16,
    pub y: i16,
    pub z: i16,
}
define_component!(Vel, 8_002, "ResolverTestVel");

impl Pos {
    pub fn at(p: [i32; 3]) -> Self {
        Self { x: p[0], y: p[1], z: p[2] }
    }
}

impl Vel {
    pub const ZERO: Self = Self { x: 0, y: 0, z: 0 };
}

pub struct Sand;

impl GrainComponents for Sand {
    type Position = Pos;
    type Velocity = Vel;

    fn load(p: Pos, v: Vel) -> GrainMotion {
        GrainMotion { pos: [p.x, p.y, p.z], vel: [v.x, v.y, v.z] }
    }

    fn store(m: GrainMotion) -> (Pos, Vel) {
        (Pos::at(m.pos), Vel { x: m.vel[0], y: m.vel[1], z: m.vel[2] })
    }
}

pub const DIAMETER: i32 = 2_000;
pub const GRAVITY: i16 = -50;

/// Walls at `±half_width` in x and z and the floor at y = 0, as limits on
/// grain centres (one radius inside), no ceiling.
pub fn box_walls(diameter: i32, half_width: i32) -> BoxWalls {
    let r = diameter / 2;
    BoxWalls { min: [-half_width + r, r, -half_width + r], max: [half_width - r, i32::MAX, half_width - r] }
}

/// poc4's contact constants in a box of `±half_width`.
pub fn params(half_width: i32) -> SphereParams {
    SphereParams {
        diameter: DIAMETER,
        walls: box_walls(DIAMETER, half_width),
        linear_damping: 0.96,
        tangent_friction: 0.2,
        axis_jitter_epsilon: 0.000_1,
        axis_jitter_push: 1.0,
    }
}

/// A world whose pages hold `rows_per_page` rows of (id, Pos, Vel).
pub fn world_with_rows_per_page(rows_per_page: usize) -> World {
    let row = 4 + std::mem::size_of::<Pos>() + std::mem::size_of::<Vel>();
    let bytes = NonZeroUsize::new(rows_per_page * row).unwrap();
    World::with_page_budget(PageBudget::with_l2_bytes(bytes))
}

/// A fixed pseudo-random sequence (LCG), `next(bound)` in `0..bound`.
pub fn lcg(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |bound| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (state >> 33) % bound
    }
}

/// `0..count` in a fixed shuffled order (rows mixed, as after grains move).
pub fn shuffled(count: usize, seed: u64) -> Vec<usize> {
    let mut next = lcg(seed);
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, next(i as u64 + 1) as usize);
    }
    order
}

/// `count` grains on a cubic lattice `cols × cols` per layer with spacing
/// `spacing`, layers upward from the floor, spawned in a shuffled order.
/// Returns the half width of a box with room for every column at one
/// diameter apart, so the overlap can be removed completely.
pub fn spawn_lattice(world: &mut World, count: usize, cols: usize, spacing: i32) -> i32 {
    let lattice_half = (cols as i32 * spacing) / 2;
    for i in shuffled(count, 0x2545_F491_4F6C_DD1D) {
        let (layer, rest) = ((i / (cols * cols)) as i32, i % (cols * cols));
        let (row, col) = ((rest / cols) as i32, (rest % cols) as i32);
        let x = -lattice_half + spacing / 2 + col * spacing;
        let z = -lattice_half + spacing / 2 + row * spacing;
        let y = DIAMETER / 2 + layer * spacing;
        latch_core::spawn!(world, Pos { x, y, z }, Vel::ZERO);
    }
    (cols as i32 + 1) * DIAMETER / 2
}

/// `count` grains on a lattice of one diameter, `cols × cols` per layer,
/// each moved by a fixed pseudo-random offset of up to `jitter` units per
/// axis, spawned in a shuffled order. Returns the half width of a box with
/// one spare diameter of room.
pub fn spawn_jittered(world: &mut World, count: usize, cols: usize, jitter: i32) -> i32 {
    let half_width = (cols as i32 + 2) * DIAMETER / 2;
    let mut next = lcg(0x9E37_79B9_7F4A_7C15);
    let span = 2 * jitter as u64 + 1;
    for i in shuffled(count, 0x9E37_79B9_7F4A_7C15) {
        let (layer, rest) = ((i / (cols * cols)) as i32, i % (cols * cols));
        let (row, col) = ((rest / cols) as i32, (rest % cols) as i32);
        let mut offset = || next(span) as i32 - jitter;
        let x = -half_width + 2 * DIAMETER + col * DIAMETER + offset();
        let y = DIAMETER + layer * DIAMETER + offset();
        let z = -half_width + 2 * DIAMETER + row * DIAMETER + offset();
        latch_core::spawn!(world, Pos { x, y, z }, Vel::ZERO);
    }
    half_width
}

/// poc4's movement step: gravity, integrate, clamp to the walls.
/// Reads the current buffer, writes the next one, page by page.
pub fn gravity_step(world: &mut World, params: &SphereParams) {
    let limit = params.diameter - 1;
    move_all(world, |p, v| {
        let vel = [i32::from(v.x), (i32::from(v.y) + i32::from(GRAVITY)).clamp(-limit, limit), i32::from(v.z)];
        let mut pos = [p.x + vel[0], p.y + vel[1], p.z + vel[2]];
        let mut vel = vel;
        for a in 0..3 {
            let (lo, hi) = (params.walls.min[a], params.walls.max[a]);
            if pos[a] < lo || pos[a] > hi {
                pos[a] = pos[a].clamp(lo, hi);
                vel[a] = 0;
            }
        }
        (Pos::at(pos), Vel { x: vel[0] as i16, y: vel[1] as i16, z: vel[2] as i16 })
    });
}

/// Apply `step` to every grain: reads the current buffer, writes the next
/// one, then swaps.
pub fn move_all(world: &mut World, step: impl Fn(Pos, Vel) -> (Pos, Vel)) {
    let ids = [Pos::id(), Vel::id()];
    world.for_each(&ids, |storage| {
        let pages = storage.column(Pos::id()).unwrap().page_count();
        for page in 0..pages {
            let range = storage.column(Pos::id()).unwrap().page_range(page);
            let (pos_col, vel_col) = storage.columns_mut_pair(Pos::id(), Vel::id()).unwrap();
            let (pos_r, pos_w) = pos_col.slice_rw_typed::<Pos>(range.clone()).unwrap();
            let (vel_r, vel_w) = vel_col.slice_rw_typed::<Vel>(range).unwrap();
            for i in 0..pos_r.len() {
                (pos_w[i], vel_w[i]) = step(pos_r[i], vel_r[i]);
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
                for c in [p.x, p.y, p.z] {
                    eat(&c.to_le_bytes());
                }
                for c in [v.x, v.y, v.z] {
                    eat(&c.to_le_bytes());
                }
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
