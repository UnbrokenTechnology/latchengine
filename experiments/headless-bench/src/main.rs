// Headless benchmark for Latch Engine (read-only investigation, not part of the repo).
// Systems are copied verbatim from crates/latch_runtime/examples/poc2_moving_triangles.rs
// (PhysicsSystem, no interaction) and poc4_falling_sand.rs (MovementSystem + CollisionSystem
// + SpatialHashGrid). Rendering is removed; everything else follows the examples' tick order.
#![allow(dead_code, unused_imports, unused_variables)]

mod poc2_sys;
mod poc4_sys;

use std::time::Instant;

fn max_rss_mb() -> f64 {
    unsafe {
        let mut ru: libc_rusage = std::mem::zeroed();
        getrusage(0, &mut ru);
        ru.ru_maxrss as f64 / (1024.0 * 1024.0) // macOS reports bytes
    }
}
#[repr(C)]
struct timeval { tv_sec: i64, tv_usec: i32 }
#[repr(C)]
struct libc_rusage {
    ru_utime: timeval, ru_stime: timeval, ru_maxrss: i64, rest: [i64; 13],
}
extern "C" { fn getrusage(who: i32, usage: *mut libc_rusage) -> i32; }

fn stats(v: &mut Vec<f64>) -> String {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = v.iter().sum::<f64>() / v.len() as f64;
    format!("avg={:.2} p50={:.2} max={:.2}", avg, v[v.len() / 2], v[v.len() - 1])
}

fn nointeract(n: usize, ticks: usize) {
    use poc2_sys::*;
    use latch_core::ecs::World;
    use latch_core::spawn;
    use std::f32::consts::PI;
    let t0 = Instant::now();
    let mut world = World::new();
    let f = n as f32;
    for i in 0..n {
        let angle = (i as f32 / f) * 2.0 * PI;
        let radius_ndc = 0.3 + (i as f32 / f) * 0.4;
        let radius_units = (radius_ndc * UNITS_PER_NDC as f32) as i32;
        let pos = Position { x: (angle.cos() * radius_units as f32) as i32, y: (angle.sin() * radius_units as f32) as i32 };
        let s = 5000.0;
        let vel = Velocity { x: ((angle + 3.0 * PI / 2.0).cos() * s) as i16, y: ((angle + 3.0 * PI / 2.0).sin() * s) as i16 };
        let color = Color { r: ((i % 100) * 255 / 100) as u8, g: (255 - (i % 100) * 255 / 100) as u8, b: 128 };
        spawn!(world, pos, vel, color);
    }
    let spawn_s = t0.elapsed().as_secs_f64();
    let mut phys = PhysicsSystem::new(&mut world);
    let mut times = Vec::new();
    for _ in 0..ticks {
        let t = Instant::now();
        phys.run(&mut world, 1.0 / 60.0);
        world.swap_buffers();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "nointeract n={} spawn={:.2}s tick_ms[{}] rayon_threads={} max_rss={:.0}MB",
        n, spawn_s, stats(&mut times), rayon::current_num_threads(), max_rss_mb()
    );
}

fn sand(n: usize, ticks: usize, layout: &str, iterations: usize, budget_s: f64) {
    use poc4_sys::*;
    use latch_core::ecs::{QueryRegistry, RelationBuffer, SpatialHashConfig, SpatialHashGrid, World};
    use latch_core::ecs::query::{reset_spatial_hash_metrics, spatial_hash_metrics_snapshot};
    use latch_core::spawn;
    let t0 = Instant::now();
    let mut world = World::new();
    for i in 0..n {
        let (x, y) = match layout {
            // Same as poc4 App::new(): 50 columns, one-particle gaps, falls into a pile.
            "poc4" => {
                let cols = 50; let row = i / cols; let col = i % cols;
                let spacing = PARTICLE_DIAMETER * 2;
                let start_x = -(cols as i32 * spacing) / 2;
                let start_y = (FLOOR_Y + PARTICLE_RADIUS) + (row as i32 * spacing);
                (start_x + col as i32 * spacing, start_y + 0)
            }
            // Already-settled pile: 190 columns (fits poc4's walls), particles touching.
            _ => {
                let cols = 190; let row = i / cols; let col = i % cols;
                let spacing = PARTICLE_DIAMETER;
                let start_x = -(cols as i32 * spacing) / 2;
                (start_x + col as i32 * spacing, (FLOOR_Y + PARTICLE_RADIUS) + row as i32 * spacing)
            }
        };
        let hue = (i % 100) as i32;
        spawn!(world, Position { x, y }, Velocity { x: 0, y: 0 },
            Color { r: ((hue * 255) / 100) as u8, g: 127, b: (((100 - hue) * 255) / 100) as u8 });
    }
    let spawn_s = t0.elapsed().as_secs_f64();
    let mut movement = MovementSystem::new(&mut world);
    let mut collision = CollisionSystem::new(&mut world, iterations);
    let mut queries = QueryRegistry::new();
    queries.register(Box::new(SpatialHashGrid::new(SpatialHashConfig::new(
        Position::ID, PARTICLE_RADIUS, PARTICLE_DIAMETER, COLLISION_RELATION))));
    let mut rb = RelationBuffer::new(2048, 256);
    let (mut mv, mut rq, mut co, mut tot) = (vec![], vec![], vec![], vec![]);
    let mut rels = 0usize;
    reset_spatial_hash_metrics();
    let start = Instant::now();
    let mut done = 0;
    for _ in 0..ticks {
        let ta = Instant::now();
        movement.run(&mut world);
        world.swap_buffers();
        let tb = Instant::now();
        rb.clear();
        queries.rebuild_all(&world, &mut rb);
        world.swap_buffers();
        let tc = Instant::now();
        collision.run(&mut world, &rb);
        world.swap_buffers();
        let td = Instant::now();
        mv.push((tb - ta).as_secs_f64() * 1e3);
        rq.push((tc - tb).as_secs_f64() * 1e3);
        co.push((td - tc).as_secs_f64() * 1e3);
        tot.push((td - ta).as_secs_f64() * 1e3);
        rels = rb.len();
        done += 1;
        if start.elapsed().as_secs_f64() > budget_s { break; }
    }
    let m = spatial_hash_metrics_snapshot();
    println!(
        "sand layout={} n={} iters={} ticks_run={} spawn={:.2}s relations_last_tick={} ({:.1}/entity)\n  movement_ms[{}]\n  rebuild_queries_ms[{}]\n  collision_ms[{}]\n  total_ms[{}]\n  spatial: emit_calls/tick={} lookups/tick={} bucket_allocs_total={} max_rss={:.0}MB",
        layout, n, iterations, done, spawn_s, rels, rels as f64 / n as f64,
        stats(&mut mv), stats(&mut rq), stats(&mut co), stats(&mut tot),
        m.emit_calls / m.total_calls.max(1), m.bucket_lookups / m.total_calls.max(1), m.bucket_allocs, max_rss_mb()
    );
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let ticks: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(60);
    match a.get(1).map(|s| s.as_str()) {
        Some("nointeract") => nointeract(n, ticks),
        Some("sand") => sand(n, ticks,
            a.get(4).map(|s| s.as_str()).unwrap_or("pile"),
            a.get(5).and_then(|s| s.parse().ok()).unwrap_or(10),
            a.get(6).and_then(|s| s.parse().ok()).unwrap_or(60.0)),
        Some("pairtest") => pairtest(),
        _ => eprintln!("usage: bench nointeract|sand N TICKS [poc4|pile] [iters] [budget_s]"),
    }
}

// Two particles closer than the contact radius; does the spatial hash report the pair?
fn pairtest() {
    use poc4_sys::*;
    use latch_core::ecs::{QueryRegistry, RelationBuffer, SpatialHashConfig, SpatialHashGrid, World};
    use latch_core::spawn;
    for (a, b) in [((0, 0), (1999, 0)), ((500, 0), (2400, 0)), ((999, 0), (2998, 0)), ((0, 0), (0, 1500))] {
        let mut world = World::new();
        spawn!(world, Position { x: a.0, y: a.1 }, Velocity { x: 0, y: 0 }, Color { r: 0, g: 0, b: 0 });
        spawn!(world, Position { x: b.0, y: b.1 }, Velocity { x: 0, y: 0 }, Color { r: 0, g: 0, b: 0 });
        let mut q = QueryRegistry::new();
        q.register(Box::new(SpatialHashGrid::new(SpatialHashConfig::new(
            Position::ID, PARTICLE_RADIUS, PARTICLE_DIAMETER, COLLISION_RELATION))));
        let mut rb = RelationBuffer::new(2048, 256);
        q.rebuild_all(&world, &mut rb);
        let d = (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt();
        println!("pair {:?}-{:?} dist={:.0} (contact radius {}) -> relations found={}", a, b, d, PARTICLE_DIAMETER, rb.len());
    }
}
