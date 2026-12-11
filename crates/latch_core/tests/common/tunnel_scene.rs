//! One grain fired along +x at a target: a single grain, a wall of grains,
//! or the box wall. Reports whether it ends up beyond the target.

use super::limits_scene::params_for;
use super::sand_scene::{states_by_entity, world_with_rows_per_page, Pos, Vel};
use super::sim_tick::free_tick;
use latch_core::collision::{RegionResolver, ResolverConfig};

pub const D: i32 = 2_000;

#[derive(Clone, Copy, Debug)]
pub enum Target {
    /// One resting grain at x = 0.
    Grain,
    /// A slab of touching grains, 3 thick (x = 0..2D) and 5 × 5 across.
    GrainWall,
    /// The box wall at x = 6D (grain centres stop at 6D - D/2).
    BoxWall,
}

impl Target {
    /// Largest x the fired grain's centre may reach without passing through.
    fn limit(self) -> i32 {
        match self {
            Target::Grain => 0,
            Target::GrainWall => 2 * D,
            Target::BoxWall => 6 * D - D / 2,
        }
    }
}

/// Fire from 16 start phases (so every phase of the step is covered) and
/// run 6 ticks without gravity. True if any run ends beyond the target.
pub fn passes_through(target: Target, speed: i32) -> bool {
    (0..16).any(|phase| {
        let mut world = world_with_rows_per_page(64);
        let half_width = if matches!(target, Target::BoxWall) { 6 * D } else { 400 * D };
        let params = params_for(D, half_width);
        let start = -3 * D - 1 - phase * speed / 16;
        let y = 50 * D;
        latch_core::spawn!(world, Pos { x: start, y: y + 7, z: 3 }, Vel { x: speed.min(32_767) as i16, ..Vel::ZERO });
        match target {
            Target::Grain => {
                latch_core::spawn!(world, Pos { x: 0, y, z: 0 }, Vel::ZERO);
            }
            Target::GrainWall => {
                for c in 0..3 {
                    for r in -2..=2 {
                        for k in -2..=2 {
                            latch_core::spawn!(world, Pos { x: c * D, y: y + r * D, z: k * D }, Vel::ZERO);
                        }
                    }
                }
            }
            Target::BoxWall => {}
        }
        let mut resolver = RegionResolver::new(params, ResolverConfig::default());
        for _ in 0..6 {
            free_tick(&mut world, &mut resolver, 0);
        }
        states_by_entity(&world)[0].1.x > target.limit()
    })
}

/// Speeds tried by the measurements: shares of a diameter up to the i16 limit.
pub fn speeds() -> Vec<(f64, i32)> {
    [0.5, 0.9, 1.0, 1.5, 2.0, 4.0, 8.0, 16.38]
        .iter()
        .map(|&share| (share, ((f64::from(D) * share) as i32).min(i32::from(i16::MAX))))
        .collect()
}
