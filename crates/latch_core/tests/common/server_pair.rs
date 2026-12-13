//! Two servers in one process that split a collision scene at a plane
//! `x = border`, each with border copies of the other's entities, next to
//! one server holding everything.

use super::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{RegionResolver, ResolverConfig, SphereParams};
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{EntityRecord, Key, Schedule, Simulation, System, TickInputs};
use std::collections::BTreeMap;

/// Which of the other server's entities each server gets copies of.
#[derive(Clone, Copy, Debug)]
pub enum Copies {
    /// The `n` nearest to the border (for a single line of bodies).
    Nearest(usize),
    /// All within this many units of the border.
    Within(u64),
}

pub type Scene = Vec<(Key, Pos, Vel)>;

/// Collision as the only system, reading border copies.
pub fn collision_schedule(params: SphereParams, config: ResolverConfig) -> Schedule {
    let mut resolver = RegionResolver::new(params, config);
    Schedule::build(vec![System::new("collision")
        .reads::<Key>()
        .writes::<Pos>()
        .writes::<Vel>()
        .looks_up::<Pos>()
        .looks_up::<Vel>()
        .run_world_with_copies(move |world, copies, _| {
            resolver.run_with_copies::<Sand>(world, copies)?;
            Ok(())
        })])
    .unwrap()
}

pub fn one_server(scene: &Scene, params: SphereParams, config: ResolverConfig) -> Simulation {
    let mut sim = Simulation::new(collision_schedule(params, config), 1);
    for &(key, pos, vel) in scene {
        sim.spawn(key, EntityBuilder::new().with(pos).with(vel)).unwrap();
    }
    sim
}

pub struct ServerPair {
    /// `servers[0]` owns everything at `x < border`, `servers[1]` the rest.
    pub servers: [Simulation; 2],
    pub border: i32,
    pub copies: Copies,
    /// Entities that changed owner so far.
    pub handed_over: usize,
}

impl ServerPair {
    /// Split `scene`; the servers create it in opposite orders, so rows
    /// differ between them and from one server.
    pub fn new(scene: &Scene, params: SphereParams, config: ResolverConfig, border: i32, copies: Copies) -> Self {
        let reversed: Scene = scene.iter().rev().copied().collect();
        let servers = [(scene, 0), (&reversed, 1)].map(|(scene, side)| {
            let part = scene.iter().filter(|(_, p, _)| usize::from(p.x >= border) == side).copied().collect();
            one_server(&part, params, config)
        });
        let mut pair = Self { servers, border, copies, handed_over: 0 };
        pair.exchange();
        pair.handed_over = 0;
        pair
    }

    /// Both servers compute the tick alone, from their own entities and the
    /// copies they got before it.
    pub fn tick(&mut self, inputs: &TickInputs) {
        for server in &mut self.servers {
            server.tick(inputs).unwrap();
        }
    }

    /// What the network does between ticks: entities that crossed the border
    /// change owner, then each server gets fresh copies.
    pub fn exchange(&mut self) {
        for from in 0..2 {
            for key in self.servers[from].keys() {
                let pos = self.servers[from].get::<Pos>(key).unwrap();
                if usize::from(pos.x >= self.border) != from {
                    let record = self.servers[from].take(key).unwrap();
                    self.servers[1 - from].insert(&record).unwrap();
                    self.handed_over += 1;
                }
            }
        }
        for to in 0..2 {
            let copies = self.copies_for(to);
            self.servers[to].set_ghosts(&copies).unwrap();
        }
    }

    /// Keys copied to server `to` for the next tick.
    pub fn copied_keys(&self, to: usize) -> Vec<Key> {
        let other = &self.servers[1 - to];
        let mut near: Vec<(u64, Key)> = other
            .keys()
            .into_iter()
            .map(|k| ((i64::from(other.get::<Pos>(k).unwrap().x) - i64::from(self.border)).unsigned_abs(), k))
            .collect();
        near.sort_unstable();
        match self.copies {
            Copies::Nearest(n) => near.truncate(n),
            Copies::Within(distance) => near.retain(|&(d, _)| d <= distance),
        }
        near.into_iter().map(|(_, k)| k).collect()
    }

    fn copies_for(&self, to: usize) -> Vec<EntityRecord> {
        self.copied_keys(to).into_iter().map(|k| self.servers[1 - to].record(k).unwrap()).collect()
    }

    /// The two hashes add up to the hash of one server with the same state.
    pub fn state_hash(&self) -> u64 {
        self.servers[0].state_hash().wrapping_add(self.servers[1].state_hash())
    }

    pub fn states(&self) -> BTreeMap<Key, (Pos, Vel)> {
        let mut all = states(&self.servers[0]);
        all.extend(states(&self.servers[1]));
        all
    }
}

pub fn states(sim: &Simulation) -> BTreeMap<Key, (Pos, Vel)> {
    sim.keys().into_iter().map(|k| (k, (sim.get::<Pos>(k).unwrap(), sim.get::<Vel>(k).unwrap()))).collect()
}

/// Run the pair next to one server for `ticks` ticks, calling `between`
/// before each tick, and return the first tick after which they differ.
pub fn first_difference(
    pair: &mut ServerPair,
    single: &mut Simulation,
    ticks: u64,
    inputs: impl Fn(u64) -> TickInputs,
    mut between: impl FnMut(u64, &mut ServerPair),
) -> Option<u64> {
    for t in 0..ticks {
        between(t, pair);
        let inputs = inputs(t);
        single.tick(&inputs).unwrap();
        pair.tick(&inputs);
        // Before the exchange: what each server computed alone.
        let same = pair.state_hash() == single.state_hash();
        assert_eq!(same, pair.states() == states(single), "tick {t}: hash and states disagree");
        if !same {
            return Some(t);
        }
        pair.exchange();
    }
    None
}
