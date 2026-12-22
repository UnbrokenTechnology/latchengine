//! Mixed scenes (sizes, masses, links) on two servers in one process, next
//! to one server holding everything. As `server_pair`, plus links and the
//! copying of linked groups as a whole.

use super::mixed_scene::{distance, MixedScene, State};
use super::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{DistanceLink, RegionResolver, ResolverConfig, SphereBody, SphereParams};
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{relation_owner, EntityRecord, Key, Schedule, Simulation, System, TickInputs};
use std::collections::{BTreeMap, BTreeSet};

/// Which of the other server's spheres each server gets copies of.
#[derive(Clone, Copy, Debug)]
pub enum Reach {
    /// All within this many units of the border, where a linked group counts
    /// as one body: if one of it is in reach, so is all of it, and the
    /// distance goes on from each of its members. This is the rule.
    Groups(f64),
    /// The same, taking a linked sphere like any other. Not enough.
    Spheres(f64),
    /// The `n` nearest to the border.
    Nearest(usize),
}

pub fn mixed_schedule(params: SphereParams, config: ResolverConfig) -> Schedule {
    let mut resolver = RegionResolver::new(params, config);
    Schedule::build(vec![System::new("collision")
        .reads::<Key>()
        .writes::<Pos>()
        .writes::<Vel>()
        .looks_up::<Pos>()
        .looks_up::<Vel>()
        .looks_up::<SphereBody>()
        .looks_up::<DistanceLink>()
        .run_world_with_copies(move |world, copies, _| {
            resolver.run_with_copies::<Sand>(world, copies)?;
            Ok(())
        })])
    .unwrap()
}

/// A server holding the spheres `ours` says, and the links that go with them.
fn server(scene: &MixedScene, params: SphereParams, config: ResolverConfig, ours: impl Fn(Key) -> bool, reversed: bool) -> Simulation {
    let mut sim = Simulation::new(mixed_schedule(params, config), 1);
    let mut add = |key: Key, builder: EntityBuilder| sim.spawn(key, builder).unwrap();
    let mut balls: Vec<_> = scene.balls.iter().filter(|b| ours(b.key)).collect();
    if reversed {
        balls.reverse();
    }
    for b in balls {
        let vel = Vel { x: b.vel[0], y: b.vel[1], z: b.vel[2], ..Vel::ZERO };
        add(b.key, EntityBuilder::new().with(Pos::at(b.pos)).with(vel).with(b.body));
    }
    for &(key, link) in &scene.links {
        if relation_owner(link.a, ours(link.a), link.b, ours(link.b)) {
            add(key, EntityBuilder::new().with(link));
        }
    }
    sim
}

pub fn one_mixed_server(scene: &MixedScene, params: SphereParams, config: ResolverConfig) -> Simulation {
    server(scene, params, config, |_| true, false)
}

pub struct MixedPair {
    /// `servers[0]` owns every sphere at `x < border`, `servers[1]` the rest.
    /// A link goes with the sphere of the smaller key.
    pub servers: [Simulation; 2],
    pub border: i32,
    pub reach: Reach,
    pub handed_over: usize,
    /// Keys of the spheres copied to each server for the next tick.
    pub copied: [BTreeSet<Key>; 2],
    links: Vec<(Key, DistanceLink)>,
    /// Spheres joined by links, without immovable ones.
    groups: Vec<Vec<Key>>,
}

impl MixedPair {
    pub fn new(scene: &MixedScene, params: SphereParams, config: ResolverConfig, border: i32, reach: Reach) -> Self {
        let side: BTreeMap<Key, usize> = scene.balls.iter().map(|b| (b.key, usize::from(b.pos[0] >= border))).collect();
        let servers = [0, 1].map(|s| server(scene, params, config, |k| side[&k] == s, s == 1));
        let mut pair = Self {
            servers,
            border,
            reach,
            handed_over: 0,
            copied: Default::default(),
            links: scene.links.clone(),
            groups: groups(scene),
        };
        pair.exchange();
        pair.handed_over = 0;
        pair
    }

    pub fn tick(&mut self, inputs: &TickInputs) {
        for server in &mut self.servers {
            server.tick(inputs).unwrap();
        }
    }

    /// Between ticks: hand over what crossed the border, then send copies.
    pub fn exchange(&mut self) {
        for from in 0..2 {
            for (key, (pos, _)) in self.owned(from) {
                if usize::from(pos.x >= self.border) != from {
                    self.hand_over(key, from);
                    self.handed_over += 1;
                }
            }
        }
        for i in 0..self.links.len() {
            let (key, link) = self.links[i];
            let owner = |k: Key| usize::from(self.servers[1].contains(k));
            let (now, wanted) = (owner(key), relation_owner(link.a, owner(link.a), link.b, owner(link.b)));
            if now != wanted {
                self.hand_over(key, now);
            }
        }
        for to in 0..2 {
            let copied = self.in_reach(to);
            let other = &self.servers[1 - to];
            let known = |k: Key| copied.contains(&k) || self.servers[to].contains(k);
            let links = self.links.iter().filter(|(key, l)| other.contains(*key) && known(l.a) && known(l.b));
            let records: Vec<EntityRecord> =
                copied.iter().chain(links.map(|(key, _)| key)).map(|&k| other.record(k).unwrap()).collect();
            self.servers[to].set_ghosts(&records).unwrap();
            self.copied[to] = copied;
        }
    }

    fn hand_over(&mut self, key: Key, from: usize) {
        let record = self.servers[from].take(key).unwrap();
        self.servers[1 - from].insert(&record).unwrap();
    }

    fn owned(&self, server: usize) -> BTreeMap<Key, State> {
        sphere_states(&self.servers[server])
    }

    fn in_reach(&self, to: usize) -> BTreeSet<Key> {
        let theirs = self.owned(1 - to);
        let from_border = |p: Pos| (f64::from(p.x) - f64::from(self.border)).abs();
        let mut far: BTreeMap<Key, f64> = theirs.iter().map(|(&k, s)| (k, from_border(s.0))).collect();
        let limit = match self.reach {
            Reach::Nearest(n) => {
                let mut near: Vec<(i64, Key)> = far.iter().map(|(&k, &d)| (d as i64, k)).collect();
                near.sort_unstable();
                return near.into_iter().take(n).map(|(_, k)| k).collect();
            }
            Reach::Spheres(limit) => limit,
            Reach::Groups(limit) => {
                // Until nothing gets nearer: a group may lead to the next.
                let mut changed = true;
                while std::mem::take(&mut changed) {
                    for group in &self.groups {
                        let ours = group.iter().any(|k| !far.contains_key(k));
                        let nearest = group.iter().filter_map(|k| far.get(k)).fold(f64::MAX, |m, &d| m.min(d));
                        let nearest = if ours { 0.0 } else { nearest };
                        if nearest > limit {
                            continue;
                        }
                        let members: Vec<Pos> = group.iter().filter_map(|k| theirs.get(k)).map(|s| s.0).collect();
                        for (k, d) in &mut far {
                            let place = theirs[k].0;
                            let by_group = members.iter().map(|&m| distance(m, place)).fold(f64::MAX, f64::min) + nearest;
                            if by_group < *d {
                                *d = by_group;
                                changed = true;
                            }
                        }
                    }
                }
                limit
            }
        };
        far.into_iter().filter(|&(_, d)| d <= limit).map(|(k, _)| k).collect()
    }

    pub fn state_hash(&self) -> u64 {
        self.servers[0].state_hash().wrapping_add(self.servers[1].state_hash())
    }

    pub fn states(&self) -> BTreeMap<Key, State> {
        let mut all = self.owned(0);
        all.extend(self.owned(1));
        all
    }
}

/// Every sphere a server owns.
pub fn sphere_states(sim: &Simulation) -> BTreeMap<Key, State> {
    super::mixed_scene::states_by_key(sim.world())
}

fn groups(scene: &MixedScene) -> Vec<Vec<Key>> {
    let movable: BTreeSet<Key> = scene.balls.iter().filter(|b| b.body.mass != SphereBody::IMMOVABLE).map(|b| b.key).collect();
    let mut group_of: BTreeMap<Key, Key> = movable.iter().map(|&k| (k, k)).collect();
    for (_, l) in &scene.links {
        if let (Some(&a), Some(&b)) = (group_of.get(&l.a), group_of.get(&l.b)) {
            group_of.values_mut().filter(|g| **g == b).for_each(|g| *g = a);
        }
    }
    let mut groups: BTreeMap<Key, Vec<Key>> = BTreeMap::new();
    for (key, group) in group_of {
        groups.entry(group).or_default().push(key);
    }
    // What hangs on an immovable sphere needs it too.
    for (_, l) in &scene.links {
        for (fixed, held) in [(l.a, l.b), (l.b, l.a)] {
            if !movable.contains(&fixed) && movable.contains(&held) {
                groups.values_mut().filter(|g| g.contains(&held)).for_each(|g| g.push(fixed));
            }
        }
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

/// Run the pair next to one server and return the first tick after which
/// they differ. `between` runs before each tick.
pub fn first_mixed_difference(
    pair: &mut MixedPair,
    single: &mut Simulation,
    ticks: u64,
    inputs: impl Fn(u64) -> TickInputs,
    mut between: impl FnMut(u64, &mut MixedPair),
) -> Option<u64> {
    for t in 0..ticks {
        between(t, pair);
        let inputs = inputs(t);
        single.tick(&inputs).unwrap();
        pair.tick(&inputs);
        let same = pair.state_hash() == single.state_hash();
        assert_eq!(same, pair.states() == sphere_states(single), "tick {t}: hash and states disagree");
        if !same {
            return Some(t);
        }
        pair.exchange();
    }
    None
}
