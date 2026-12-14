//! Run with --release --ignored --nocapture and RAYON_NUM_THREADS set.
mod common;

use common::keyed_pile::jittered_grains;
use common::sand_scene::{params, shuffled, Sand, Vel};
use latch_core::collision::{RegionResolver, ResolverConfig};
use latch_core::ecs::World;
use std::time::Instant;

#[test]
#[ignore = "compare tick times on one layout"]
fn compare_solvers() {
    for scene in ["awake", "sleeping", "falling"] {
        let mut model = params(60_000);
        let mut velocity = Vel::ZERO;
        let mut grains = jittered_grains(25, 20, 20, if scene == "awake" { 300 } else { 0 });
        match scene {
            "awake" => {
                model.sleep.ticks = 0;
                model.walls = params(26_000).walls;
            }
            "sleeping" => {
                velocity.rest = model.sleep.ticks;
                for (_, p) in &mut grains {
                    p.y -= 1000;
                }
            }
            _ => {
                for (_, p) in &mut grains {
                    p.x *= 2;
                    p.z *= 2;
                    p.y = p.y * 2 + 5_000_000;
                }
            }
        }
        for order_free in [false, true] {
            let mut world = World::new();
            for i in shuffled(grains.len(), 123) {
                let (key, p) = grains[i];
                latch_core::spawn!(world, key, p, velocity);
            }
            let mut solver = RegionResolver::new(
                model,
                ResolverConfig {
                    order_free,
                    ..Default::default()
                },
            );
            let mut times = Vec::new();
            let warm = if scene == "awake" { 80 } else { 10 };
            let mut asleep = 0;
            for tick in 0..warm + 40 {
                let start = Instant::now();
                let stats = solver.run::<Sand>(&mut world).unwrap();
                world.swap_buffers();
                if tick >= warm {
                    times.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                asleep = stats.asleep;
            }
            assert_eq!(asleep, if scene == "sleeping" { 10_000 } else { 0 });
            times.sort_by(f64::total_cmp);
            println!(
                "cost {} {scene} {order_free} {:.3} {:.3}",
                rayon::current_num_threads(),
                times[20],
                times[37]
            );
        }
    }
}
