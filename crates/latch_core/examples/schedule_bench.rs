//! Scheduler cost against calling the same systems by hand.
//!
//! `cargo run --release -p latch_core --example schedule_bench [entities...]`
//! (default 100 and 1000000). One archetype of walkers (Key, Pos, Vel,
//! Thrust, Health, Cooldown) and four systems in two stages: steer, regen
//! and cooldown, then move. "By hand" runs the same kernels over the same
//! double-buffered columns page by page (rayon over pages when there are
//! threads), writing each next row directly and swapping the written
//! columns after each stage, with no copy, no access checks and no plan.
//! Each case runs warm-up ticks, then 7 runs of N ticks; the median run's
//! mean time per tick is printed. With 100 entities the scheduled time is
//! almost all overhead.

use latch_core::define_component;
use latch_core::ecs::{Component, ComponentId, EntityBuilder, World};
use latch_core::math::Rng;
use latch_core::scheduler::{Key, RandomStream, Schedule, Simulation, System, TickInputs};
use rayon::prelude::*;
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Pos {
    x: i32,
    y: i32,
}
define_component!(Pos, 8_201, "BenchPos");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Vel {
    x: i32,
    y: i32,
}
define_component!(Vel, 8_202, "BenchVel");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Thrust {
    x: i32,
    y: i32,
}
define_component!(Thrust, 8_203, "BenchThrust");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Health {
    hp: i32,
    max: i32,
}
define_component!(Health, 8_204, "BenchHealth");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Cooldown {
    left: i32,
}
define_component!(Cooldown, 8_205, "BenchCooldown");
latch_core::define_random_stream!(Regen, 2);

const RUNS: usize = 7;

// The kernels, shared by both versions.
#[inline(always)]
fn steer(v: Vel, t: Thrust, p: Pos) -> Vel {
    let mut v = Vel {
        x: v.x + t.x - v.x / 16,
        y: v.y + t.y - v.y / 16,
    };
    if (p.x >= 20_000 && v.x > 0) || (p.x <= -20_000 && v.x < 0) {
        v.x = -v.x;
    }
    if (p.y >= 20_000 && v.y > 0) || (p.y <= -20_000 && v.y < 0) {
        v.y = -v.y;
    }
    v
}
#[inline(always)]
fn regen(h: Health, r: u64) -> Health {
    Health {
        hp: (h.hp + (r % 5) as i32 - 2).clamp(0, h.max),
        max: h.max,
    }
}
#[inline(always)]
fn cool(c: Cooldown) -> Cooldown {
    Cooldown {
        left: if c.left <= 0 { 30 } else { c.left - 1 },
    }
}
#[inline(always)]
fn advance(p: Pos, v: Vel) -> Pos {
    Pos {
        x: p.x + v.x,
        y: p.y + v.y,
    }
}

fn schedule() -> Schedule {
    Schedule::build(vec![
        System::new("steer")
            .reads::<Thrust>()
            .reads::<Pos>()
            .writes::<Vel>()
            .each(|c| {
                let (t, p, v) = (c.read::<Thrust>()?, c.read::<Pos>()?, c.write::<Vel>()?);
                for i in 0..c.len() {
                    v[i] = steer(v[i], t[i], p[i]);
                }
                Ok(())
            }),
        System::new("regen")
            .writes::<Health>()
            .rolls::<Regen>()
            .each(|c| {
                let (keys, h) = (c.keys()?, c.write::<Health>()?);
                let rolls = c.rolls::<Regen>()?;
                for i in 0..c.len() {
                    h[i] = regen(h[i], rolls.of(keys[i]).next_u64());
                }
                Ok(())
            }),
        System::new("cooldown").writes::<Cooldown>().each(|c| {
            for x in c.write::<Cooldown>()?.iter_mut() {
                *x = cool(*x);
            }
            Ok(())
        }),
        System::new("move")
            .reads::<Vel>()
            .writes::<Pos>()
            .each(|c| {
                let (v, p) = (c.read::<Vel>()?, c.write::<Pos>()?);
                for i in 0..c.len() {
                    p[i] = advance(p[i], v[i]);
                }
                Ok(())
            }),
    ])
    .expect("bench schedule")
}

fn walker(i: u64) -> EntityBuilder {
    let s = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    EntityBuilder::new()
        .with(Pos {
            x: (s % 40_000) as i32 - 20_000,
            y: ((s >> 20) % 40_000) as i32 - 20_000,
        })
        .with(Vel {
            x: (s >> 40) as i32 % 64,
            y: (s >> 48) as i32 % 64,
        })
        .with(Thrust {
            x: (i % 5) as i32 - 2,
            y: (i % 3) as i32 - 1,
        })
        .with(Health { hp: 50, max: 100 })
        .with(Cooldown {
            left: (i % 30) as i32,
        })
}

fn sim(entities: usize) -> Simulation {
    let mut sim = Simulation::new(schedule(), 7);
    for i in 0..entities as u64 {
        sim.spawn(Key(i), walker(i)).unwrap();
    }
    sim
}

/// Median over runs of the mean ms per tick.
fn median_ms(ticks: usize, mut tick: impl FnMut()) -> f64 {
    for _ in 0..ticks.min(20) {
        tick();
    }
    let mut runs: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..ticks {
                tick();
            }
            start.elapsed().as_secs_f64() * 1e3 / ticks as f64
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[RUNS / 2]
}

/// One page of every column the systems use, as raw pointers: current
/// (read) and next (write) buffer of each.
struct PageView {
    keys: *const Key,
    len: usize,
    cols: [(*const u8, *mut u8); 5],
}
// SAFETY: each view is one page; pages never overlap and each tick step
// writes one column's next buffer only.
unsafe impl Send for PageView {}
unsafe impl Sync for PageView {}

const POS: usize = 0;
const VEL: usize = 1;
const THRUST: usize = 2;
const HEALTH: usize = 3;
const COOLDOWN: usize = 4;

fn order() -> [ComponentId; 5] {
    [
        Pos::id(),
        Vel::id(),
        Thrust::id(),
        Health::id(),
        Cooldown::id(),
    ]
}

/// Raw views of every page (taken once: pages do not move while no entity
/// is spawned or despawned, and the swaps below exchange the two buffers,
/// so the views are swapped alongside).
fn pages(world: &mut World) -> Vec<PageView> {
    let ids: Vec<_> = world.archetypes().map(|(id, _)| id).collect();
    let mut out = Vec::new();
    for arch in ids {
        let storage = world.storage_mut(arch).unwrap();
        if storage.is_empty() {
            continue;
        }
        let key_col = storage.get_column_ptr(Key::id()).unwrap();
        let col_ptrs: Vec<_> = order()
            .iter()
            .map(|&id| storage.get_column_ptr(id).unwrap())
            .collect();
        // SAFETY: the pointers come from `&mut` storage and are distinct
        // columns; nothing else touches the world while the bench runs.
        unsafe {
            for page in 0..(*key_col).page_count() {
                let range = (*key_col).page_range(page);
                let keys = (*key_col)
                    .slice_read_typed::<Key>(range.clone())
                    .unwrap()
                    .as_ptr();
                let mut cols = [(std::ptr::null(), std::ptr::null_mut()); 5];
                for (slot, &col) in col_ptrs.iter().enumerate() {
                    let (cur, nxt) = (*col).slice_rw(range.clone()).unwrap();
                    cols[slot] = (cur.as_ptr(), nxt.as_mut_ptr());
                }
                out.push(PageView {
                    keys,
                    len: range.len(),
                    cols,
                });
            }
        }
    }
    out
}

/// Typed current and next slices of column `slot` in `view`.
///
/// # Safety
/// `T` must be the column's type and the caller the only writer of `nxt`.
unsafe fn rw<'a, T>(view: &PageView, slot: usize) -> (&'a [T], &'a mut [T]) {
    let (cur, nxt) = view.cols[slot];
    (
        std::slice::from_raw_parts(cur.cast::<T>(), view.len),
        std::slice::from_raw_parts_mut(nxt.cast::<T>(), view.len),
    )
}

/// The same four systems by hand on a world of the same entities.
struct ByHand {
    world: World,
    views: Vec<PageView>,
    tick: u64,
}

impl ByHand {
    fn new(entities: usize) -> Self {
        let mut world = World::new();
        for i in 0..entities as u64 {
            world.spawn(walker(i).with(Key(i))).unwrap();
        }
        let views = pages(&mut world);
        Self {
            world,
            views,
            tick: 0,
        }
    }

    fn swap(&mut self, slot: usize) {
        let id = order()[slot];
        let ids: Vec<_> = self.world.archetypes().map(|(id, _)| id).collect();
        for arch in ids {
            if let Ok(col) = self.world.storage_mut(arch).unwrap().column_mut(id) {
                col.swap_buffers();
            }
        }
        for view in &mut self.views {
            let (cur, nxt) = view.cols[slot];
            view.cols[slot] = (nxt as *const u8, cur as *mut u8);
        }
    }

    fn tick(&mut self) {
        // The numbers the scheduler's `Regen` stream gives with seed 7.
        let mix = |n| Rng::new(n).next_u64();
        let regen_base = mix(mix(mix(7) ^ self.tick) ^ u64::from(Regen::ID));
        let stage1 = |view: &PageView| unsafe {
            let (t, _) = rw::<Thrust>(view, THRUST);
            let (p, _) = rw::<Pos>(view, POS);
            let (v, v_next) = rw::<Vel>(view, VEL);
            for i in 0..view.len {
                v_next[i] = steer(v[i], t[i], p[i]);
            }
            let keys = std::slice::from_raw_parts(view.keys, view.len);
            let (h, h_next) = rw::<Health>(view, HEALTH);
            for i in 0..view.len {
                h_next[i] = regen(h[i], mix(regen_base ^ keys[i].0));
            }
            let (c, c_next) = rw::<Cooldown>(view, COOLDOWN);
            for i in 0..view.len {
                c_next[i] = cool(c[i]);
            }
        };
        let stage2 = |view: &PageView| unsafe {
            let (v, _) = rw::<Vel>(view, VEL);
            let (p, p_next) = rw::<Pos>(view, POS);
            for i in 0..view.len {
                p_next[i] = advance(p[i], v[i]);
            }
        };
        if rayon::current_num_threads() > 1 {
            self.views.par_iter().for_each(stage1);
        } else {
            self.views.iter().for_each(stage1);
        }
        self.swap(VEL);
        self.swap(HEALTH);
        self.swap(COOLDOWN);
        if rayon::current_num_threads() > 1 {
            self.views.par_iter().for_each(stage2);
        } else {
            self.views.iter().for_each(stage2);
        }
        self.swap(POS);
        self.tick += 1;
    }
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![100, 1_000_000]
    } else {
        sizes
    };
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    let max_threads = all.min(8);
    println!(
        "{:>9} {:>7} {:>12} {:>12} {:>9}",
        "entities", "threads", "scheduled ms", "by hand ms", "ratio"
    );
    for &n in &sizes {
        let ticks = if n <= 10_000 { 20_000 } else { 40 };
        for threads in [1, max_threads] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let (scheduled, by_hand, same) = pool.install(|| {
                let mut s = sim(n);
                let mut h = ByHand::new(n);
                let inputs = TickInputs::new();
                let scheduled = median_ms(ticks, || s.tick(&inputs).unwrap());
                let by_hand = median_ms(ticks, || h.tick());
                // Both ran the same number of ticks: same positions?
                let same = (0..n.min(1000) as u64).all(|i| {
                    let a = s.get::<Pos>(Key(i)).unwrap();
                    let loc = h
                        .world
                        .locate(latch_core::ecs::Entity::new(i as u32, 0))
                        .unwrap();
                    let b = h
                        .world
                        .storage(loc.archetype)
                        .unwrap()
                        .column(Pos::id())
                        .unwrap()
                        .slice_read_typed::<Pos>(loc.index..loc.index + 1)
                        .unwrap()[0];
                    (a.x, a.y) == (b.x, b.y)
                });
                (scheduled, by_hand, same)
            });
            println!(
                "{n:>9} {threads:>7} {:>12.4} {:>12.4} {:>9.2}{}",
                scheduled,
                by_hand,
                scheduled / by_hand,
                if same { "" } else { "  (STATES DIFFER)" }
            );
        }
    }
    // Snapshot cost (rollback keeps one per tick).
    let n = *sizes.iter().max().unwrap();
    let s = sim(n);
    let start = Instant::now();
    let snap = s.save();
    let save_ms = start.elapsed().as_secs_f64() * 1e3;
    let mut r = Simulation::new(schedule(), 7);
    let start = Instant::now();
    r.restore(&snap).unwrap();
    let restore_ms = start.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    let hash = s.state_hash();
    let hash_ms = start.elapsed().as_secs_f64() * 1e3;
    println!(
        "{n} entities: save {save_ms:.1} ms ({} MB), restore {restore_ms:.1} ms, state hash {hash_ms:.1} ms ({hash:016x})",
        snap.byte_len() / 1_000_000
    );
}
