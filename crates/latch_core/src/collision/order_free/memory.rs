//! The buffers a tick works in, kept from tick to tick.
//!
//! Scratch space, never state: a tick writes every entry before it reads it,
//! so what an earlier tick left here (perhaps of another world, a bigger one,
//! or a tick that is being run again) cannot reach a result. Fresh buffers
//! give the same bits; the tests below fill every buffer with garbage to prove it.
//!
//! Asking the system for this memory every tick was a fifth of the tick on
//! many threads: the pages are handed out empty one by one, on one thread.

use super::body::Body;
use super::impact::ImpactMemory;
use super::pair_pass::PassMemory;
use super::record::Mark;
use super::solver::PassState;
use crate::collision::GrainMotion;
use crate::ecs::ArchetypeId;

/// The buffers are given back after this many ticks in a row (about ten
/// seconds) in which less than a quarter of them was needed.
const TICKS_TOO_BIG: u32 = 600;

#[derive(Default)]
pub(crate) struct TickMemory {
    pub bodies: Vec<Body>,
    /// Every archetype with spheres and the index of its first body.
    pub archetypes: Vec<(ArchetypeId, usize)>,
    pub solve: SolveMemory,
    pub solved: Vec<GrainMotion>,
    pub order: OrderMemory,
    ticks_too_big: u32,
}

/// What putting the solved bodies in cell order works in.
#[derive(Default)]
pub(crate) struct OrderMemory {
    /// The bodies that are solved, if they are not all.
    pub part: Vec<Body>,
    /// The other buffer while bodies are put in order.
    pub sorted: Vec<Body>,
    /// The entry of `solved` of every body, in the order they were gathered.
    pub place: Vec<u32>,
}

/// What `solver::solve` works in.
#[derive(Default)]
pub(crate) struct SolveMemory {
    pub states: [Vec<PassState>; 2],
    /// Every body's impact record.
    pub marks: Vec<Mark>,
    pub impact: ImpactMemory,
    /// The pairs, and what each pass finds of them.
    pub pass: PassMemory,
}

impl TickMemory {
    /// Call after a tick: gives the buffers back when the world has been
    /// much smaller than them for a while.
    pub fn end_tick(&mut self) {
        let too_big = self.bodies.len() < self.bodies.capacity() / 4;
        self.ticks_too_big = if too_big { self.ticks_too_big + 1 } else { 0 };
        if self.ticks_too_big >= TICKS_TOO_BIG {
            *self = Self::default();
        }
    }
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
    use super::super::link_groups::LinkGroups;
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
            self.marks.clear();
            self.marks.resize(self.marks.capacity(), Mark::GARBAGE);
            self.impact.scribble();
            self.pass = PassMemory::garbage(self.pass.pairs.len(), self.pass.presses[0].len());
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
                let asleep = i < 20;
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
        let links = LinkGroups::default;
        for iterations in [0, 1, 2, 10] {
            let config = ResolverConfig { iterations, ..ResolverConfig::default() };
            let mut kept = TickMemory::default();
            // Grow, shrink, grow, nothing at all, grow.
            for (tick, count) in [100, 700, 40, 1_500, 0, 900, 1_501].into_iter().enumerate() {
                let bodies = || heap(count, tick as i32, &params);
                let (mut order, mut kept_order) = (OrderMemory::default(), std::mem::take(&mut kept.order));
                let (mut solve, mut expected) = (SolveMemory::default(), Vec::new());
                let fresh = solve_bodies(&mut bodies(), links(), count, &params, &config, &mut order, &mut solve, &mut expected);
                kept.solve.scribble();
                let again = solve_bodies(&mut bodies(), links(), count, &params, &config, &mut kept_order, &mut kept.solve, &mut kept.solved);
                assert!(order.place == kept_order.place);
                kept.order = kept_order;
                assert!(fresh == again && expected == kept.solved, "{iterations} passes, {count} bodies");
                assert!(count < 100 || iterations == 0 || !kept.solve.pass.presses[0].is_empty(), "no unequal pair");
            }
        }
    }

    #[test]
    fn buffers_far_too_big_for_long_are_given_back() {
        let body = heap(1, 0, &SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0; 3],
            contact_margin: 0,
            linear_damping: crate::Fraction::new(1.0),
            tangent_friction: crate::Fraction::new(0.0),
            sleep: SleepParams::OFF,
        })[0];
        let mut memory = TickMemory { bodies: vec![body; 1_000], ..TickMemory::default() };
        unset(&mut memory.solve.states[0], 1_000);
        let small_ticks = |memory: &mut TickMemory, ticks: u32| {
            for _ in 0..ticks {
                memory.bodies.truncate(100);
                memory.end_tick();
            }
        };
        small_ticks(&mut memory, TICKS_TOO_BIG - 1);
        // One big tick starts the count again.
        memory.bodies.resize(1_000, body);
        memory.end_tick();
        small_ticks(&mut memory, TICKS_TOO_BIG - 1);
        assert!(memory.bodies.capacity() >= 1_000 && !memory.solve.states[0].is_empty());
        small_ticks(&mut memory, 1);
        assert!(memory.bodies.capacity() == 0 && memory.solve.states[0].capacity() == 0);
    }
}
