//! The buffers a tick works in, kept from tick to tick.
//!
//! Scratch space, never state: a tick writes every entry before it reads it,
//! so what an earlier tick left here (perhaps of another world, a bigger one,
//! or a tick that is being run again) cannot reach a result. Fresh buffers
//! give the same bits; the tests below fill every buffer with garbage to prove it.
//!
//! Asking the system for this memory every tick costs time on many threads:
//! the pages are handed out empty one by one, on one thread.

use super::active::ActiveMemory;
use super::body::Body;
use super::cell_order::CurveMemory;
use super::impact::ImpactMemory;
use super::link_groups::{Link, LinkGroups, LinkWork};
use super::pair_pass::PassMemory;
use super::relations::Relations;
use super::solver::{PassState, Wishes};
use super::wake::WakeMemory;
use crate::collision::GrainMotion;
use crate::collision::parts::PerThread;
use crate::ecs::ArchetypeId;

/// Grows to what the biggest tick needed and is kept as long as the resolver:
/// memory is asked for once, not again after every quiet spell.
#[derive(Default)]
pub(crate) struct TickMemory {
    pub bodies: Vec<Body>,
    /// Every archetype with spheres and the index of its first body.
    pub archetypes: Vec<(ArchetypeId, usize)>,
    pub solve: SolveMemory,
    pub solved: Vec<GrainMotion>,
    pub order: OrderMemory,
    /// The link entities as they were gathered, and as groups of bodies.
    pub gathered_links: Vec<Link>,
    pub links: LinkGroups,
}

/// What choosing the bodies to solve, putting them in cell order, finding
/// those that touch and waking sleepers work in.
#[derive(Default)]
pub(crate) struct OrderMemory {
    /// The bodies that are solved, if they are not all.
    pub part: Vec<Body>,
    /// The other buffer while bodies are put in order.
    pub sorted: Vec<Body>,
    /// The entry of `solved` of every body, in the order they were gathered.
    pub place: Vec<u32>,
    /// Every body's index among those that are solved, for the links.
    pub member: Vec<u32>,
    pub curve: CurveMemory,
    pub active: ActiveMemory,
    /// The bodies that are solved, in rising order and in cell order, and
    /// those of the solve before this one.
    pub rising: Vec<u32>,
    pub members: Vec<u32>,
    pub numbered: Vec<u32>,
    /// The new state of those that are solved, if they are not all.
    pub moved: Vec<GrainMotion>,
    pub relations: Relations,
    pub wake: WakeMemory,
}

/// What `solver::solve` works in.
#[derive(Default)]
pub(crate) struct SolveMemory {
    pub states: [Vec<PassState>; 2],
    pub impact: ImpactMemory,
    pub links: LinkWork,
    /// The pairs, and what each pass finds of them.
    pub pass: PassMemory,
    pub wishes: PerThread<Wishes>,
}

/// The first `count` entries of `buffer`, grown if it is shorter. They hold
/// whatever was there: write before reading.
pub(super) fn unset<T: Copy + Default>(buffer: &mut Vec<T>, count: usize) -> &mut [T] {
    if buffer.len() < count {
        if buffer.capacity() < count {
            // Nothing in it is worth copying. Some room to grow, so that a
            // slowly growing world does not come here every tick.
            *buffer = Vec::with_capacity(count + count / 8);
        }
        buffer.resize(count, T::default());
    }
    &mut buffer[..count]
}

/// `count` entries that all hold `value`.
pub(super) fn filled<T: Copy>(buffer: &mut Vec<T>, count: usize, value: T) -> &mut [T] {
    buffer.clear();
    buffer.resize(count, value);
    buffer
}

#[cfg(test)]
mod tests {
    use super::super::tick::solve_bodies;
    use super::*;
    use crate::collision::{BoxWalls, ResolverConfig, SleepParams, SphereBody, SphereParams};

    impl SolveMemory {
        /// Fill every buffer to its end with values no tick would leave.
        fn scribble(&mut self) {
            for states in &mut self.states {
                states.clear();
                states.resize(states.capacity(), PassState::GARBAGE);
            }
            self.impact.scribble();
            self.pass = PassMemory::garbage(self.pass.pairs.len(), self.pass.presses[0].len());
        }
    }

    impl OrderMemory {
        fn scribble(&mut self, bodies: &[Body]) {
            let Self { part, sorted, place, member, curve, active, rising, members, numbered, moved, relations, wake } = self;
            [part, sorted].into_iter().for_each(|list| *list = bodies.iter().rev().copied().collect());
            [place, member, rising, members, numbered].into_iter().for_each(|list| *list = vec![3; 7]);
            *moved = vec![GrainMotion { pos: [9; 3], ..GrainMotion::default() }; 5];
            curve.scribble();
            active.scribble();
            relations.scribble();
            wake.scribble();
        }
    }

    /// A falling heap of unequal spheres, some of them asleep on the floor.
    fn heap(count: usize, tick: i32, params: &SphereParams) -> Vec<Body> {
        let mut seed = 11 + tick as u64;
        let mut next = |bound: i32| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((seed >> 33) % bound as u64) as i32
        };
        (0..count as i32)
            .map(|i| {
                let pos = [i % 8 * 1_900 + next(300), i / 64 * 1_900 + 1_000 + next(300), i / 8 % 8 * 1_900 + next(300)];
                // A few, or enough that only a part is solved.
                let asleep = i < if tick % 2 == 0 { 20 } else { count as i32 / 4 };
                let vel = if asleep { [0; 3] } else { [next(1_200) as i16 - 600, -next(1_500) as i16, 0] };
                let rest = if asleep { params.sleep.ticks } else { 0 };
                let shape = SphereBody { diameter: 2_000, mass: [1, 1_000, 3, 40, 1][i as usize % 5] };
                Body::new(i as u64, GrainMotion { pos, vel, rest, ..GrainMotion::default() }, shape, false, params)
            })
            .collect()
    }

    #[test]
    fn garbage_in_the_buffers_reaches_no_result() {
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls { min: [0, 1_000, 0], max: [14_000, i32::MAX, 14_000] },
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::for_diameter(2_000),
        };
        for iterations in [0, 1, 2, 10] {
            let config = ResolverConfig { iterations, ..ResolverConfig::default() };
            let mut kept = TickMemory::default();
            // Grow, shrink, grow, nothing at all, grow.
            for (tick, count) in [100, 700, 40, 1_500, 0, 900, 1_501].into_iter().enumerate() {
                let bodies = || heap(count, tick as i32, &params);
                let (mut order, mut kept_order) = (OrderMemory::default(), std::mem::take(&mut kept.order));
                let (mut solve, mut expected) = (SolveMemory::default(), Vec::new());
                let fresh = solve_bodies(&mut bodies(), &mut LinkGroups::default(), count, &params, &config, &mut order, &mut solve, &mut expected);
                kept.solve.scribble();
                kept_order.scribble(&heap(50, 99, &params));
                let again = solve_bodies(&mut bodies(), &mut LinkGroups::default(), count, &params, &config, &mut kept_order, &mut kept.solve, &mut kept.solved);
                assert!(order.place == kept_order.place);
                kept.order = kept_order;
                assert!(fresh == again && expected == kept.solved, "{iterations} passes, {count} bodies");
                assert!(count < 100 || iterations == 0 || !kept.solve.pass.presses[0].is_empty(), "no unequal pair");
            }
        }
    }
}
