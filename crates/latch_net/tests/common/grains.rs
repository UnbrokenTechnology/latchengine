//! Equal spheres and the order-free solver, around the border x = 0.

use super::sand_scene::{lcg, params, Pos, Sand, Vel, DIAMETER};
use super::{Given, Ran, Scene};
use latch_core::collision::{RegionResolver, ResolverConfig, SphereParams};
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Schedule, System};
use latch_core::Key;
use latch_net::authority::AuthorityMap;
use latch_net::territory::Territory;
use latch_net::NodeId;

/// Fewer than the default 10, so that copies reach less far than the scene.
pub const PASSES: usize = 4;
/// No grain moves farther than this in a tick (checked by `fastest`).
pub const MAX_STEP: u32 = 1_800;

fn solver(params: SphereParams) -> RegionResolver {
    let config = ResolverConfig {
        order_free: true,
        iterations: PASSES,
        ..ResolverConfig::default()
    };
    RegionResolver::new(params, config)
}

/// Collision, and nothing else.
pub fn schedule(params: SphereParams) -> Schedule {
    let mut solver = solver(params);
    let collision = System::new("collision")
        .reads::<Key>()
        .writes::<Pos>()
        .writes::<Vel>()
        .looks_up::<Pos>()
        .looks_up::<Vel>()
        .run_world_with_copies(move |world, copies, _| {
            solver.run_with_copies::<Sand>(world, copies)?;
            Ok(())
        });
    Schedule::build(vec![collision]).unwrap()
}

/// How far copies must reach by the solver's own rule.
pub fn rule(params: SphereParams) -> u32 {
    let distance = solver(params).copy_distance_for_equal_masses(DIAMETER as u32, MAX_STEP);
    u32::try_from(distance).unwrap()
}

pub fn two_cells(margin: u32) -> Territory {
    Territory::new(AuthorityMap::two_cells(NodeId(0), NodeId(1)), margin).placed_by::<Pos>()
}

/// A floor and far walls.
pub fn floor() -> SphereParams {
    params(400_000)
}

/// No floor, no gravity, no walls in reach.
pub fn space() -> SphereParams {
    let mut params = params(4_000_000);
    params.gravity = [0; 3];
    params.walls.min[1] = -4_000_000;
    params.sleep = latch_core::collision::SleepParams::OFF;
    params
}

pub fn moving(x: i16) -> Vel {
    Vel { x, ..Vel::ZERO }
}

pub fn grain(at: [i32; 3], vel: Vel) -> EntityBuilder {
    EntityBuilder::new().with(Pos::at(at)).with(vel)
}

/// A strip of `cols * rows * layers` grains across the border, a little out of line.
pub fn block(cols: i32, rows: i32, layers: i32, seed: u64) -> Scene {
    let mut next = lcg(seed);
    let mut off = || next(301) as i32 - 150;
    let place = |n: i32, of: i32| (2 * n + 1 - of) * (DIAMETER + 100) / 2;
    let mut scene = Vec::new();
    for layer in 0..layers {
        for row in 0..rows {
            for col in 0..cols {
                let at = [
                    place(col, cols) + off(),
                    DIAMETER / 2 + 200 + layer * (DIAMETER + 200) + off(),
                    place(row, rows) + off(),
                ];
                scene.push((Key(scene.len() as u64 + 1), grain(at, Vel::ZERO)));
            }
        }
    }
    scene
}

/// Shoves along the ground for random grains of a `block` of `cols` columns,
/// every other one for a grain that started near the border, up to `most_late` ticks late,
/// each given to a random server whoever owns the grain.
pub fn shoves(
    seed: u64,
    (cols, grains): (u64, u64),
    ticks: u64,
    servers: u64,
    most_late: u64,
) -> Vec<Given<Vel>> {
    let mut next = lcg(seed ^ 0x5110E5);
    let mut out: Vec<Given<Vel>> = Vec::new();
    for tick in 0..ticks {
        for _ in 0..next(4) {
            let mut n = next(grains);
            if next(2) == 0 {
                // One of the ten columns at the border.
                n = n / cols * cols + cols / 2 - 5 + next(10);
            }
            let key = Key(1 + n);
            if out.iter().any(|i| i.tick == tick && i.key == key) {
                continue;
            }
            let (x, z) = (next(2_001) as i16 - 1_000, next(601) as i16 - 300);
            out.push(Given {
                tick,
                key,
                value: Vel {
                    x,
                    y: 0,
                    z,
                    ..Vel::ZERO
                },
                late: next(most_late + 1),
                to: next(servers) as usize,
            });
        }
    }
    out
}

/// Longest step any grain is about to make at the end, gravity included.
pub fn fastest(ran: &Ran) -> f64 {
    let sim = ran.game.simulation();
    let speeds = sim.keys().into_iter().map(|key| {
        let v = sim.get::<Vel>(key).unwrap();
        let step = [f64::from(v.x), f64::from(v.y) - 50., f64::from(v.z)];
        step.iter().map(|c| c * c).sum::<f64>().sqrt()
    });
    speeds.fold(0., f64::max)
}
