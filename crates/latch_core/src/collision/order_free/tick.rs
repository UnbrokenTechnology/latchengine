//! One tick of the order-free mode over a world and its border copies.

use super::body::Body;
use super::gather::{gather_bodies, gather_links};
use super::link_groups::LinkGroups;
use super::relations::Relations;
use super::solver::{solve, Scene};
use super::wake::{find_woken, Wake};
use crate::collision::grain_writeback::write_back;
use crate::collision::{BoxWalls, GrainComponents, GrainMotion, ResolverConfig, ResolverError, ResolverStats, SphereParams};
use crate::ecs::World;
use rayon::prelude::*;

/// What the tick works from.
pub(crate) struct OrderFreeTick<'a> {
    pub params: &'a SphereParams,
    pub config: &'a ResolverConfig,
    /// Boxes in which sleeping grains wake.
    pub wake_boxes: &'a [BoxWalls],
}

impl OrderFreeTick<'_> {
    /// Solve `world`'s grains together with `copies` (grains other servers
    /// own, as of the start of the tick). Both are solved the same way;
    /// only `world`'s results are written, to its next buffer. The copies'
    /// own results would be wrong near the edge of what was copied and are
    /// dropped.
    pub fn run<G: GrainComponents>(&self, world: &mut World, copies: Option<&World>) -> Result<ResolverStats, ResolverError> {
        let mut bodies = Vec::new();
        let archetypes = gather_bodies::<G>(world, self.params, self.wake_boxes, &mut bodies)?;
        let owned = bodies.len();
        if let Some(copies) = copies {
            gather_bodies::<G>(copies, self.params, self.wake_boxes, &mut bodies)?;
        }
        let mut links = Vec::new();
        for world in std::iter::once(&*world).chain(copies) {
            gather_links(world, &mut links)?;
        }
        if bodies.len() > u32::MAX as usize {
            return Err(ResolverError::TooManyRows { rows: bodies.len() });
        }
        let links = LinkGroups::build(links, &mut bodies, self.params)?;
        let (solved, mut stats) = solve_bodies(&bodies, &links, owned, self.params, self.config);
        stats.halo_grains = bodies.len() - owned;
        for (archetype, first) in archetypes {
            let Some(storage) = world.storage_mut(archetype) else { continue };
            let rows = storage.entity_count();
            let slot_of_row: Vec<u32> = (first as u32..(first + rows) as u32).collect();
            write_back::<G>(storage, &solved, &slot_of_row, self.config.writeback_tile_rows)?;
        }
        Ok(stats)
    }
}

/// The new state of the first `owned` bodies.
fn solve_bodies(bodies: &[Body], links: &LinkGroups, owned: usize, params: &SphereParams, config: &ResolverConfig) -> (Vec<GrainMotion>, ResolverStats) {
    let margin = params.contact_margin.max(0) as u32;
    let waking = bodies.iter().any(|b| b.wakes_above);
    // Nothing moves or wakes in a world that is asleep: no need to look.
    let still = !waking && bodies.iter().all(Body::is_still);
    let relations = if still { Relations::none(bodies.len()) } else { Relations::find(bodies, links, margin) };
    solve_related(Scene { bodies, relations: &relations, links, params, alt: config.alternates }, owned, config)
}

fn solve_related(scene: Scene, owned: usize, config: &ResolverConfig) -> (Vec<GrainMotion>, ResolverStats) {
    let Scene { bodies, relations, params, .. } = scene;
    let passes = config.iterations;
    let state = solve(scene, passes, config.impact_reach);
    let woken = find_woken(bodies, relations, &state, params, passes);
    let solved: Vec<GrainMotion> = (0..owned).into_par_iter().map(|i| state.finish(i, scene, woken[i])).collect();
    let stats = ResolverStats {
        grains: owned,
        contacts: relations.pair_count(),
        asleep: solved.iter().filter(|m| crate::collision::rest_state::is_asleep(m.rest, &params.sleep)).count(),
        woken: woken[..owned].iter().filter(|&&w| w != Wake::None).count(),
        ..ResolverStats::default()
    };
    (solved, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{SleepParams, SphereBody};

    fn next(state: &mut u64, bound: usize) -> usize {
        *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((*state >> 33) % bound as u64) as usize
    }

    /// The relations themselves are solved in a different random order every
    /// tick; nothing changes.
    #[test]
    fn relations_may_be_solved_in_any_order() {
        solve_shuffled([1, 1, 1, 1]);
    }

    /// The same where light bodies work out the pushes of several heavy ones.
    #[test]
    fn relations_of_unequal_bodies_may_be_solved_in_any_order() {
        solve_shuffled([1, 1_000, 3, 40]);
    }

    fn solve_shuffled(masses: [u32; 4]) {
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls { min: [0, 1_000, 0], max: [14_000, i32::MAX, 14_000] },
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: 0.9,
            tangent_friction: 0.2,
            sleep: SleepParams::for_diameter(2_000),
        };
        let mut seed = 7;
        let mut start: Vec<GrainMotion> = Vec::new();
        for i in 0..512i32 {
            let jitter = |seed: &mut u64| next(seed, 601) as i32 - 300;
            let pos = [i % 8 * 1_900 + 300, i / 64 * 2_000 + 1_500, i / 8 % 8 * 1_900 + 300];
            let pos = pos.map(|c| c + jitter(&mut seed));
            start.push(GrainMotion { pos, vel: [next(&mut seed, 3_000) as i16, 0, 0], rest: 0, frac: [0; 3] });
        }
        let (mut plain, mut shuffled) = (start.clone(), start);
        let links = LinkGroups::default();
        let mut reordered = false;
        for tick in 0..200 {
            let bodies = |grains: &[GrainMotion]| -> Vec<Body> {
                grains.iter().enumerate().map(|(i, &m)| Body::new(i as u64, m, SphereBody { diameter: 2_000, mass: masses[i % 4] }, false, &params)).collect()
            };
            let before = bodies(&plain);
            plain = solve_bodies(&before, &links, before.len(), &params, &ResolverConfig::default()).0;
            let before = bodies(&shuffled);
            let mut relations = Relations::find(&before, &links, 500);
            let natural: Vec<Vec<u32>> = (0..before.len()).map(|i| relations.of(i).to_vec()).collect();
            relations.shuffle(|bound| next(&mut seed, bound));
            reordered |= (0..before.len()).any(|i| relations.of(i) != natural[i]);
            shuffled = solve_related(Scene { bodies: &before, relations: &relations, links: &links, params: &params, alt: Default::default() }, before.len(), &ResolverConfig::default()).0;
            assert!(plain == shuffled, "tick {tick}");
        }
        assert!(reordered, "the shuffle changed no order");
    }
}
