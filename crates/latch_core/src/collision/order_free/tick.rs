//! One tick of the order-free mode over a world and its border copies.

use super::active::{Active, Tuning};
use super::body::Body;
use super::cell_order::sort_by_cell;
use super::gather::{gather_bodies, gather_links};
use super::link_groups::LinkGroups;
use super::memory::{filled, OrderMemory, SolveMemory, TickMemory};
use super::solver::{solve, Scene, Solved};
use super::wake::{find_woken, Wake, WakeMemory};
use crate::collision::grain_writeback::write_back;
use crate::collision::rest_state::is_asleep;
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
    /// dropped. `memory` only spares the allocations: whatever it holds,
    /// the results are the same.
    pub fn run<G: GrainComponents>(&self, world: &mut World, copies: Option<&World>, memory: &mut TickMemory) -> Result<ResolverStats, ResolverError> {
        let TickMemory { bodies, archetypes, solve, solved, order, gathered_links, links } = memory;
        bodies.clear();
        archetypes.clear();
        gather_bodies::<G>(world, self.params, self.wake_boxes, bodies, archetypes)?;
        let (owned, own_archetypes) = (bodies.len(), archetypes.len());
        if let Some(copies) = copies {
            gather_bodies::<G>(copies, self.params, self.wake_boxes, bodies, archetypes)?;
        }
        gathered_links.clear();
        for world in std::iter::once(&*world).chain(copies) {
            gather_links(world, gathered_links)?;
        }
        if bodies.len() > u32::MAX as usize {
            return Err(ResolverError::TooManyRows { rows: bodies.len() });
        }
        links.build(gathered_links, bodies, self.params, &mut solve.links)?;
        let mut stats = solve_bodies(bodies, links, owned, self.params, self.config, order, solve, solved);
        stats.halo_grains = bodies.len() - owned;
        for &(archetype, first) in &archetypes[..own_archetypes] {
            let Some(storage) = world.storage_mut(archetype) else { continue };
            let rows = storage.entity_count();
            write_back::<G>(storage, solved, &order.place[first..first + rows], self.config.writeback_tile_rows)?;
        }
        Ok(stats)
    }
}

/// Leaves the new state of the first `owned` bodies in `solved`: that of
/// body `i` at `order.place[i]`. The bodies may be put in another order.
#[allow(clippy::too_many_arguments)]
pub(super) fn solve_bodies(
    bodies: &mut Vec<Body>,
    links: &mut LinkGroups,
    owned: usize,
    params: &SphereParams,
    config: &ResolverConfig,
    order: &mut OrderMemory,
    memory: &mut SolveMemory,
    solved: &mut Vec<GrainMotion>,
) -> ResolverStats {
    solve_part(bodies, links, owned, params, config, Some(Tuning::default()), order, memory, solved).0
}

/// How a tick was solved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Solving {
    /// Bodies searched and solved.
    bodies: usize,
    /// Times the active set had to grow and the tick was solved again.
    again: u32,
}

/// Nothing moves or wakes, and nothing that is still can wake a sleeper: no
/// body changes. A still immovable body can, if it was placed inside the
/// sleeper. Those are looked at even if nothing moves: otherwise a body far
/// away, which another server may not hold, would decide what they do.
pub(super) fn nothing_moves(bodies: &[Body]) -> bool {
    bodies.iter().all(|b| b.is_still() && !b.wakes_above) && !(bodies.iter().any(|b| b.immovable) && bodies.iter().any(|b| b.asleep))
}

/// What a tick leaves of a still body that nothing reached: what
/// `Solved::finish` gives for it.
pub(super) fn at_rest(body: &Body) -> GrainMotion {
    if body.immovable {
        body.motion
    } else {
        GrainMotion { vel: [0; 3], frac: [0; 3], ..body.motion }
    }
}

/// `solve_bodies` from a solve of the active set (see [`Active`]) or,
/// without `tuning`, of all bodies. Both give the same bits. Only the bodies
/// that are solved are put in cell order: for a world that sleeps, sorting
/// all of them would cost half as much again as the rest of its tick.
#[allow(clippy::too_many_arguments)]
fn solve_part(
    bodies: &mut Vec<Body>,
    links: &mut LinkGroups,
    owned: usize,
    params: &SphereParams,
    config: &ResolverConfig,
    tuning: Option<Tuning>,
    order: &mut OrderMemory,
    memory: &mut SolveMemory,
    solved: &mut Vec<GrainMotion>,
) -> (ResolverStats, Solving) {
    let margin = params.contact_margin.max(0) as u32;
    let asleep = |solved: &[GrainMotion]| solved.iter().filter(|m| is_asleep(m.rest, &params.sleep)).count();
    let all_at_rest = |bodies: &[Body], solved: &mut Vec<GrainMotion>, place: &mut Vec<u32>| {
        solved.clear();
        solved.extend(bodies[..owned].iter().map(at_rest));
        place.clear();
        place.extend(0..bodies.len() as u32);
    };
    let OrderMemory { part, sorted, place, member, curve, active, rising, members, numbered, moved, relations, wake } = order;
    if nothing_moves(bodies) {
        all_at_rest(bodies, solved, place);
        let stats = ResolverStats { grains: owned, asleep: asleep(solved), ..ResolverStats::default() };
        return (stats, Solving::default());
    }
    let Some(mut active) = tuning.and_then(|tuning| Active::choose(bodies, params, config, tuning, active)) else {
        sort_by_cell(bodies, owned, sorted, place, curve);
        if !links.is_empty() {
            links.renumber(|i| place[i as usize]);
        }
        relations.find(bodies, links, margin);
        let stats = solve_related(Scene { bodies, relations, links, params }, owned, config, memory, wake, solved);
        return (stats, Solving { bodies: bodies.len(), again: 0 });
    };
    // Whether `links` holds the numbers of the members in `numbered`.
    let mut again = false;
    loop {
        active.members(rising);
        let owned_members = rising.partition_point(|&i| (i as usize) < owned);
        part.clear();
        part.extend(rising.iter().map(|&i| bodies[i as usize]));
        sort_by_cell(part, owned_members, sorted, place, curve);
        in_order(rising, place, members);
        if !links.is_empty() {
            let member = filled(member, bodies.len(), u32::MAX);
            for (k, &i) in members.iter().enumerate() {
                member[i as usize] = k as u32;
            }
            links.renumber(|i| member[if again { numbered[i as usize] } else { i } as usize]);
        }
        relations.find(part, links, margin);
        let scene = Scene { bodies: part, relations, links, params };
        let state = solve(scene, config.iterations, config.impact_reach, memory);
        if active.widen(members, |k| state.last[k].struck) {
            std::mem::swap(numbered, members);
            again = true;
            continue;
        }
        let mut stats = finish(scene, &state, owned_members, config, wake, moved);
        all_at_rest(bodies, solved, place);
        for (&i, &moved) in members.iter().zip(&*moved) {
            solved[i as usize] = moved;
        }
        stats.grains = owned;
        stats.asleep = asleep(solved);
        return (stats, Solving { bodies: members.len(), again: active.rounds });
    }
}

/// Leaves `members` in `moved`, each at its new `place`.
pub(super) fn in_order(members: &[u32], place: &[u32], moved: &mut Vec<u32>) {
    let moved = filled(moved, members.len(), 0);
    for (&i, &new) in members.iter().zip(place) {
        moved[new as usize] = i;
    }
}

fn solve_related(scene: Scene, owned: usize, config: &ResolverConfig, memory: &mut SolveMemory, wake: &mut WakeMemory, solved: &mut Vec<GrainMotion>) -> ResolverStats {
    let state = solve(scene, config.iterations, config.impact_reach, memory);
    finish(scene, &state, owned, config, wake, solved)
}

/// Wake-ups; leaves the new state of the scene's first `owned` bodies in
/// `solved`.
fn finish(scene: Scene, state: &Solved, owned: usize, config: &ResolverConfig, wake: &mut WakeMemory, solved: &mut Vec<GrainMotion>) -> ResolverStats {
    let Scene { bodies, relations, params, .. } = scene;
    let woken = find_woken(bodies, relations, state, params, config.iterations, wake);
    (0..owned).into_par_iter().map(|i| state.finish(i, scene, woken[i])).collect_into_vec(solved);
    ResolverStats {
        grains: owned,
        contacts: relations.pair_count(),
        asleep: solved.iter().filter(|m| is_asleep(m.rest, &params.sleep)).count(),
        woken: woken[..owned].iter().filter(|&&w| w != Wake::None).count(),
        ..ResolverStats::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::order_free::link_groups::{Link, LinkWork};
    use crate::collision::order_free::relations::Relations;
    use crate::collision::{DistanceLink, SleepParams, SphereBody};
    use crate::scheduler::Key;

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
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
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
        let (config, memory, order) = (ResolverConfig::default(), &mut SolveMemory::default(), &mut OrderMemory::default());
        for tick in 0..200 {
            let bodies = |grains: &[GrainMotion]| -> Vec<Body> {
                grains.iter().enumerate().map(|(i, &m)| Body::new(i as u64, m, SphereBody { diameter: 2_000, mass: masses[i % 4] }, false, &params)).collect()
            };
            let mut before = bodies(&plain);
            let count = before.len();
            solve_bodies(&mut before, &mut LinkGroups::default(), count, &params, &config, order, memory, &mut plain);
            plain = order.place.iter().map(|&at| plain[at as usize]).collect();
            let before = bodies(&shuffled);
            let mut relations = Relations::of_bodies(&before, &links, 500);
            let natural: Vec<Vec<u32>> = (0..before.len()).map(|i| relations.of(i).to_vec()).collect();
            relations.shuffle(|bound| next(&mut seed, bound));
            reordered |= (0..before.len()).any(|i| relations.of(i) != natural[i]);
            let scene = Scene { bodies: &before, relations: &relations, links: &links, params: &params };
            solve_related(scene, before.len(), &config, memory, &mut WakeMemory::default(), &mut shuffled);
            assert!(plain == shuffled, "tick {tick}");
        }
        assert!(reordered, "the shuffle changed no order");
    }

    /// A world for the tests of the active set: keyed spheres and links.
    #[derive(Clone)]
    struct Lot {
        params: SphereParams,
        spheres: Vec<(u64, SphereBody, GrainMotion)>,
        links: Vec<Link>,
    }

    impl Lot {
        /// The tick's bodies, and its links built.
        fn bodies(&self) -> (Vec<Body>, LinkGroups) {
            let mut bodies: Vec<Body> = self.spheres.iter().map(|&(key, shape, motion)| Body::new(key, motion, shape, false, &self.params)).collect();
            let mut links = LinkGroups::default();
            links.build(&mut self.links.clone(), &mut bodies, &self.params, &mut LinkWork::default()).unwrap();
            (bodies, links)
        }

        /// One tick, solved in full and with the active set in several
        /// widths: all must give the same bits. `owned`: the first so many
        /// spheres are the server's own, the rest are copies.
        fn tick(&mut self, owned: usize, config: &ResolverConfig, seen: &mut Seen) {
            let (mut bodies, mut links) = self.bodies();
            let (mut full, mut order) = (Vec::new(), OrderMemory::default());
            let (full_stats, _) = solve_part(&mut bodies, &mut links, owned, &self.params, config, None, &mut order, &mut SolveMemory::default(), &mut full);
            let full: Vec<GrainMotion> = order.place[..owned].iter().map(|&at| full[at as usize]).collect();
            // Kept from one width to the next, as from tick to tick.
            let (mut memory, mut part) = (SolveMemory::default(), Vec::new());
            let tunings = [
                Tuning { worth: usize::MAX, ..Tuning::default() },
                Tuning { worth: usize::MAX, awake: 1, rounds: 8 },
                Tuning { worth: usize::MAX, awake: 1, rounds: 1 },
            ];
            for (t, tuning) in tunings.into_iter().enumerate() {
                let (bodies, mut links) = self.bodies();
                let (stats, solving) = solve_part(&mut bodies.clone(), &mut links, owned, &self.params, config, Some(tuning), &mut order, &mut memory, &mut part);
                let part: Vec<GrainMotion> = order.place[..owned].iter().map(|&at| part[at as usize]).collect();
                let differs = (0..owned).find(|&i| part[i] != full[i]);
                assert!(differs.is_none(), "tuning {t}: sphere {differs:?} of {owned}, {solving:?}");
                assert_eq!((stats.grains, stats.asleep, stats.woken), (full_stats.grains, full_stats.asleep, full_stats.woken));
                if t == 1 {
                    seen.ticks += 1;
                    seen.part += usize::from(solving.bodies > 0 && solving.bodies < bodies.len());
                    seen.again += usize::from(solving.again > 0);
                    seen.struck += usize::from((0..owned).any(|i| bodies[i].asleep && full[i].pos != bodies[i].motion.pos));
                    seen.woken += full_stats.woken;
                }
            }
            for (sphere, motion) in self.spheres.iter_mut().zip(full) {
                sphere.2 = motion;
            }
        }
    }

    /// What the compared ticks held, so that a test that compares nothing
    /// of interest fails.
    #[derive(Debug, Default)]
    struct Seen {
        ticks: usize,
        /// Ticks solved from a part of the bodies.
        part: usize,
        /// Ticks solved again because the part had to grow.
        again: usize,
        /// Ticks in which a sleeper was moved.
        struck: usize,
        woken: usize,
    }

    fn sleep_params(half: i32) -> SphereParams {
        SphereParams {
            diameter: 2_000,
            walls: BoxWalls { min: [-half, 1_000, -half], max: [half, i32::MAX, half] },
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::for_diameter(2_000),
        }
    }

    /// Sleeping spheres on the floor: a field of single ones three
    /// diameters apart and, in the middle, a block stacked `layers` high.
    /// `sizes`: diameters and masses differ.
    fn sleeping_lot(seed: &mut u64, layers: i32, sizes: bool) -> Lot {
        let params = sleep_params(60_000);
        let asleep = params.sleep.ticks;
        let mut spheres = Vec::new();
        let mut add = |pos: [i32; 3], shape: SphereBody| {
            let key = 1_000 + spheres.len() as u64 * 7 % 1_009;
            spheres.push((key, shape, GrainMotion { pos, vel: [0; 3], rest: asleep, ..GrainMotion::default() }));
        };
        let usual = SphereBody { diameter: 2_000, mass: 1 };
        for x in -8..8i32 {
            for z in -8..8i32 {
                if (-3..3).contains(&x) && (-3..3).contains(&z) {
                    continue;
                }
                let shape = match (sizes, next(seed, 4)) {
                    (true, 0) => SphereBody { diameter: 3_000, mass: 40 },
                    (true, 1) => SphereBody { diameter: 1_200, mass: 1 },
                    _ => usual,
                };
                let jitter = [next(seed, 2_001) as i32 - 1_000, next(seed, 2_001) as i32 - 1_000];
                add([x * 6_000 + 3_000 + jitter[0], 1_000 + (shape.diameter - 2_000) / 2, z * 6_000 + 3_000 + jitter[1]], shape);
            }
        }
        for y in 0..layers {
            for x in -6..6i32 {
                for z in -6..6i32 {
                    let shape = if sizes && (x + y + z).rem_euclid(5) == 0 { SphereBody { diameter: 2_000, mass: 60 } } else { usual };
                    add([x * 2_000 + 1_000, 1_000 + y * 2_000, z * 2_000 + 1_000], shape);
                }
            }
        }
        Lot { params, spheres, links: Vec::new() }
    }

    /// Things that happen to a sleeping world, from outside the solver.
    fn disturb(lot: &mut Lot, tick: usize, seed: &mut u64) {
        let count = lot.spheres.len();
        let new_key = 5_000 + tick as u64;
        match tick % 40 {
            // A shot into the block, at times a heavy one.
            3 => {
                let heavy = next(seed, 2) == 0;
                let shape = SphereBody { diameter: if heavy { 4_000 } else { 2_000 }, mass: if heavy { 300 } else { 1 } };
                let pos = [-30_000, 3_000 + next(seed, 4_000) as i32, next(seed, 8_000) as i32 - 4_000];
                lot.spheres.push((new_key, shape, GrainMotion { pos, vel: [900 + next(seed, 600) as i16, 0, 0], rest: 0, ..GrainMotion::default() }));
            }
            // A sphere is taken away: what lay on it has lost its support.
            11 => {
                lot.spheres.remove(next(seed, count));
            }
            // An impulse from outside: the game sets a velocity.
            17 => {
                let sphere = &mut lot.spheres[next(seed, count)];
                if sphere.1.mass != SphereBody::IMMOVABLE {
                    sphere.2.vel = [next(seed, 801) as i16 - 400, next(seed, 300) as i16, next(seed, 801) as i16 - 400];
                    sphere.2.rest = 0;
                }
            }
            // A wake-up from outside, as a wake box or a changed floor gives.
            23 => {
                let sphere = &mut lot.spheres[next(seed, count)];
                if sphere.1.mass != SphereBody::IMMOVABLE {
                    sphere.2.rest = crate::collision::REST_WOKEN;
                }
            }
            // A slow shot: it leans on sleepers without striking them.
            29 => {
                let pos = [next(seed, 60_000) as i32 - 30_000, 1_000, -40_000];
                lot.spheres.push((new_key, SphereBody { diameter: 2_000, mass: 1 }, GrainMotion { pos, vel: [0, 0, 70], rest: 0, ..GrainMotion::default() }));
            }
            // An immovable sphere moves through, or one stops inside sleepers.
            34 => {
                let moves = next(seed, 2) == 0;
                let pos = [next(seed, 30_000) as i32 - 15_000, 1_500, if moves { -45_000 } else { next(seed, 30_000) as i32 - 15_000 }];
                let shape = SphereBody { diameter: 3_000, mass: SphereBody::IMMOVABLE };
                lot.spheres.push((new_key, shape, GrainMotion { pos, vel: [0, 0, if moves { 400 } else { 0 }], rest: 0, ..GrainMotion::default() }));
            }
            _ => {}
        }
    }

    fn follow(mut lot: Lot, ticks: usize, mut seed: u64, config: &ResolverConfig) -> Seen {
        let mut seen = Seen::default();
        for tick in 0..ticks {
            disturb(&mut lot, tick, &mut seed);
            // Now and then the last spheres are another server's copies.
            let owned = if tick % 3 == 0 { lot.spheres.len() * 3 / 4 } else { lot.spheres.len() };
            lot.tick(owned, config, &mut seen);
        }
        seen
    }

    /// Solving only the active set gives the bits of solving every body,
    /// through shots, lost supports, impulses and wake-ups.
    #[test]
    fn the_active_set_gives_the_full_solve() {
        let mut seed = 21;
        for layers in [1, 4] {
            let seen = follow(sleeping_lot(&mut seed, layers, false), 240, seed, &ResolverConfig::default());
            println!("equal, {layers} layers: {seen:?}");
            assert!(seen.part * 2 > seen.ticks && seen.struck > 3 && seen.woken > 20, "{seen:?}");
        }
    }

    /// The same with unequal sizes and masses, where the impact estimate
    /// reaches farther than the passes.
    #[test]
    fn the_active_set_gives_the_full_solve_of_unequal_bodies() {
        let mut seed = 22;
        for (layers, reach) in [(1, 16), (4, 16), (4, 3), (3, 0)] {
            let config = ResolverConfig { impact_reach: reach, ..ResolverConfig::default() };
            let seen = follow(sleeping_lot(&mut seed, layers, true), 240, seed, &config);
            println!("unequal, {layers} layers, reach {reach}: {seen:?}");
            assert!(seen.part > 20 && seen.struck > 3 && seen.woken > 20, "{seen:?}");
        }
    }

    /// The same with chains lying among the sleepers: the links are
    /// renumbered for the part that is solved.
    #[test]
    fn the_active_set_gives_the_full_solve_with_links() {
        let mut seed = 23;
        let mut lot = sleeping_lot(&mut seed, 2, true);
        let asleep = lot.params.sleep.ticks;
        for chain in 0..6u64 {
            let (x, z) = (chain as i32 * 9_000 - 24_000, 27_000 + (chain as i32 % 2) * 6_000);
            for k in 0..4u64 {
                let key = 9_000 + chain * 10 + k;
                let moving = chain == 5;
                let motion = GrainMotion { pos: [x + k as i32 * 2_000, 1_000, z], vel: [0, 0, if moving { -300 } else { 0 }], rest: if moving { 0 } else { asleep }, ..GrainMotion::default() };
                lot.spheres.push((key, SphereBody { diameter: 2_000, mass: 5 }, motion));
                if k > 0 {
                    // One chain is a little short, so its links pull though it sleeps.
                    let length = if chain == 2 { 1_990 } else { 2_000 };
                    let link = DistanceLink { a: Key(key - 1), b: Key(key), length, reserved: 0 };
                    lot.links.push(Link { key: 20_000 + key, link });
                }
            }
        }
        let seen = follow(lot, 200, seed, &ResolverConfig::default());
        println!("links: {seen:?}");
        assert!(seen.part > 20 && seen.struck > 3, "{seen:?}");
    }

    /// Chains too far apart to touch, in a world big enough to be sorted,
    /// move as each chain does alone, which is never sorted. Solved in full
    /// and as an active set, with a server's own chains and copies.
    #[test]
    fn links_follow_their_bodies_into_cell_order() {
        const CHAINS: usize = 400;
        let params = sleep_params(10_000_000);
        let config = ResolverConfig::default();
        let mut seed = 31;
        let chains: Vec<Lot> = (0..CHAINS)
            .map(|c| {
                // Neighbors in the list are far apart in space.
                let at = c * 171 % CHAINS;
                let (x, z) = ((at % 20) as i32 * 40_000, (at / 20) as i32 * 40_000);
                let first = c as u64 * 10;
                // Not linked: a sleeping group with links is always solved.
                let still = c % 5 == 0;
                let sphere = |k: u64| {
                    let vel = if still { [0; 3] } else { [0; 3].map(|_: i32| next(&mut seed, 1_200) as i16 - 600) };
                    let rest = if still { params.sleep.ticks } else { 0 };
                    let motion = GrainMotion { pos: [x + k as i32 * 2_000, 1_000, z], vel, rest, ..GrainMotion::default() };
                    (first + k, SphereBody { diameter: 2_000, mass: [1, 5, 40, 1][k as usize] }, motion)
                };
                let spheres = (0..4).map(sphere).collect();
                let link = |k: u64| DistanceLink { a: Key(first + k), b: Key(first + k + 1), length: 2_000, reserved: 0 };
                let links = (0..if still { 0 } else { 3 }).map(|k| Link { key: 100_000 + first + k, link: link(k) }).collect();
                Lot { params, spheres, links }
            })
            .collect();
        let solve = |lot: &Lot, owned: usize, tuning: Option<Tuning>| {
            let (mut bodies, mut links) = lot.bodies();
            let (mut order, mut solved) = (OrderMemory::default(), Vec::new());
            let (_, solving) = solve_part(&mut bodies, &mut links, owned, &params, &config, tuning, &mut order, &mut SolveMemory::default(), &mut solved);
            (order.place[..owned].iter().map(|&at| solved[at as usize]).collect::<Vec<_>>(), solving.bodies)
        };
        let alone: Vec<GrainMotion> = chains.iter().flat_map(|lot| solve(lot, 4, None).0).collect();
        let all = Lot {
            params,
            spheres: chains.iter().flat_map(|c| c.spheres.clone()).collect(),
            links: chains.iter().flat_map(|c| c.links.clone()).collect(),
        };
        for owned in [4 * CHAINS, 2 * CHAINS] {
            assert!(solve(&all, owned, None).0 == alone[..owned], "all bodies solved, {owned} owned");
            let (moved, solved) = solve(&all, owned, Some(Tuning { worth: usize::MAX, ..Tuning::default() }));
            assert!((1_024..4 * CHAINS).contains(&solved), "{solved} bodies solved: not a sorted active set");
            assert!(moved == alone[..owned], "active set solved, {owned} owned");
        }
    }

    /// With one step from every awake body, a struck sleeper lies in the
    /// outermost layer: the check fails, and the wider solve is the full one.
    /// Three rows are hit one after another, each for a tick or two.
    #[test]
    fn a_struck_sleeper_at_the_edge_widens_the_active_set() {
        let params = sleep_params(200_000);
        let usual = SphereBody { diameter: 2_000, mass: 1 };
        let mut spheres: Vec<(u64, SphereBody, GrainMotion)> = Vec::new();
        for row in 0..3 {
            let z = row * 20_000;
            spheres.extend((0..40).map(|i| {
                let motion = GrainMotion { pos: [i * 1_950, 1_000, z], rest: params.sleep.ticks, ..GrainMotion::default() };
                ((row * 100 + i) as u64, usual, motion)
            }));
            let striker = GrainMotion { pos: [-3_500 - row * 7_000, 1_000, z], vel: [1_400, 0, 0], ..GrainMotion::default() };
            spheres.push(((row * 100 + 99) as u64, SphereBody { diameter: 2_000, mass: 300 }, striker));
        }
        // Two linked ones far away. When the set widens, their numbers among
        // the bodies that are solved change.
        for k in 0..2 {
            let motion = GrainMotion { pos: [k * 2_000, 1_000, 90_000], vel: [0, 300, 700 * k as i16], ..GrainMotion::default() };
            spheres.push((1_000 + k as u64, usual, motion));
        }
        let link = DistanceLink { a: Key(1_000), b: Key(1_001), length: 2_000, reserved: 0 };
        let owned = spheres.len();
        let mut lot = Lot { params, spheres, links: vec![Link { key: 2_000, link }] };
        let mut seen = Seen::default();
        for _ in 0..30 {
            lot.tick(owned, &ResolverConfig { impact_reach: 0, ..ResolverConfig::default() }, &mut seen);
        }
        assert!(seen.again > 2 && seen.struck > 2, "{seen:?}");
    }

    /// A sleeper that lies too deep in a still immovable sphere wakes, though
    /// nothing moves; a world in which nothing can wake is left as it is.
    #[test]
    fn a_sleeper_pressed_into_a_still_immovable_wakes() {
        let params = sleep_params(100_000);
        let asleep = params.sleep.ticks;
        let usual = SphereBody { diameter: 2_000, mass: 1 };
        let resting = |pos| GrainMotion { pos, rest: asleep, ..GrainMotion::default() };
        // Far sleepers, so that most of the world is still.
        let far = (0..20).map(|i| (10 + i as u64, usual, resting([20_000 + i * 6_000, 1_000, 50_000])));
        let mut lot = Lot { params, spheres: std::iter::once((2, usual, resting([1_500, 1_000, 0]))).chain(far).collect(), links: Vec::new() };
        let mut seen = Seen::default();
        let before = lot.spheres.clone();
        lot.tick(21, &ResolverConfig::default(), &mut seen);
        assert!(lot.spheres.iter().zip(&before).all(|(now, was)| now.2 == was.2));
        assert_eq!(seen.part, 0, "nothing is solved");
        lot.spheres.push((1, SphereBody { diameter: 2_000, mass: SphereBody::IMMOVABLE }, GrainMotion { pos: [0, 1_000, 0], ..GrainMotion::default() }));
        lot.tick(22, &ResolverConfig::default(), &mut seen);
        assert_eq!(lot.spheres[0].2.rest, 0, "the pressed sleeper is woken");
        assert!(lot.spheres[1..21].iter().zip(&before[1..]).all(|(now, was)| now.2 == was.2));
        assert_eq!(seen.part, 1);
    }

    /// A support wave wakes sleepers up to `iterations` steps above where it
    /// starts, all in one tick. The check after the solve cannot notice one
    /// that was left out (nothing strikes it), so the set must hold them all.
    #[test]
    fn a_support_wave_reaches_all_of_a_tower() {
        let params = sleep_params(200_000);
        let usual = SphereBody { diameter: 2_000, mass: 1 };
        let resting = |pos| GrainMotion { pos, rest: params.sleep.ticks, ..GrainMotion::default() };
        let mut spheres: Vec<(u64, SphereBody, GrainMotion)> = (0..9).map(|y| (y as u64, usual, resting([0, 1_000 + y * 2_000, 0]))).collect();
        spheres.extend((0..40).map(|i| (100 + i as u64, usual, resting([20_000 + i * 4_000, 1_000, 40_000]))));
        spheres[0].2.rest = crate::collision::REST_WOKEN;
        let mut lot = Lot { params, spheres, links: Vec::new() };
        let mut seen = Seen::default();
        lot.tick(lot.spheres.len(), &ResolverConfig::default(), &mut seen);
        assert!(lot.spheres[1..9].iter().all(|s| s.2.rest != params.sleep.ticks), "the wave wakes the whole tower");
        assert_eq!(seen.part, 1);
    }

    /// A light body strikes a row of sleeping light ones with a heavy one
    /// somewhere in it. Only the heavy one makes the impact estimate run, so
    /// the set must reach as far as the estimate does.
    #[test]
    fn an_estimate_that_hangs_on_a_far_heavy_sleeper_is_the_full_one() {
        let params = sleep_params(200_000);
        let usual = SphereBody { diameter: 2_000, mass: 1 };
        let mut seen = Seen::default();
        for heavy in 1..20 {
            for speed in [400, 1_500] {
                let resting = |pos| GrainMotion { pos, rest: params.sleep.ticks, ..GrainMotion::default() };
                let shape = |i| if i == heavy { SphereBody { diameter: 2_000, mass: 1_000 } } else { usual };
                let mut spheres: Vec<(u64, SphereBody, GrainMotion)> = (0..24).map(|i| (i as u64, shape(i), resting([i * 2_000, 1_000, 0]))).collect();
                spheres.push((99, usual, GrainMotion { pos: [-2_100, 1_000, 0], vel: [speed, 0, 0], ..GrainMotion::default() }));
                let mut lot = Lot { params, spheres, links: Vec::new() };
                for _ in 0..4 {
                    lot.tick(lot.spheres.len(), &ResolverConfig::default(), &mut seen);
                }
            }
        }
        assert!(seen.part > 20 && seen.struck > 20, "{seen:?}");
    }

    /// Two servers that hold the same bodies here and different ones far
    /// away must agree on what happens here: a sleeper pressed into a still
    /// immovable sphere, and one leaning on a sleeping chain with links too
    /// long, do the same whether or not anything moves elsewhere.
    #[test]
    fn what_moves_far_away_changes_nothing_here() {
        let params = sleep_params(400_000);
        let resting = |pos| GrainMotion { pos, rest: params.sleep.ticks, ..GrainMotion::default() };
        let usual = SphereBody { diameter: 2_000, mass: 1 };
        let pressed = Lot {
            params,
            spheres: vec![
                (1, SphereBody { diameter: 2_000, mass: SphereBody::IMMOVABLE }, GrainMotion { pos: [0, 1_000, 0], ..GrainMotion::default() }),
                (2, usual, resting([1_500, 1_000, 0])),
                (3, usual, resting([3_400, 1_000, 0])),
            ],
            links: Vec::new(),
        };
        let link = |key: u64, length| Link { key, link: DistanceLink { a: Key(key - 100), b: Key(key - 99), length, reserved: 0 } };
        let chain = Lot {
            params,
            spheres: (1..=4).map(|k| (k, usual, resting([k as i32 * 2_000, 1_000, 0]))).chain([(5, usual, resting([50, 1_440, 0])), (6, usual, resting([10_000, 1_000, 0]))]).collect(),
            links: vec![link(101, 1_600), link(102, 2_000), link(103, 1_600)],
        };
        for (name, quiet) in [("chain", chain), ("pressed", pressed)] {
            let here = quiet.spheres.len();
            let mut busy = quiet.clone();
            busy.spheres.push((9, usual, GrainMotion { pos: [-300_000, 1_000, -300_000], vel: [40, 0, 0], ..GrainMotion::default() }));
            let (mut quiet, mut seen) = (quiet, Seen::default());
            for tick in 0..30 {
                quiet.tick(here, &ResolverConfig::default(), &mut seen);
                busy.tick(here + 1, &ResolverConfig::default(), &mut seen);
                let state = |lot: &Lot| lot.spheres[..here].iter().map(|s| s.2).collect::<Vec<_>>();
                assert_eq!(state(&quiet), state(&busy), "{name}, tick {tick}");
            }
        }
    }
}
