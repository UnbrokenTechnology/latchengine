//! The exchange between two servers that split the logic scene at x = 0:
//! hand-overs, then border copies. Written in the tests until the engine
//! makes the exchange itself.

use super::logic_game::*;
use latch_core::scheduler::{relation_owner, EntityRecord, Key, Simulation};
use std::collections::{BTreeMap, BTreeSet};

/// Entities this close to the border are copied to the other server (the
/// band a spatial query would need; the tether lookups need their own
/// copies, added below).
pub const BAND: i32 = 1_000;

pub fn side(pos: Pos) -> usize {
    usize::from(pos.x >= 0)
}

/// Everything both servers hold, by key, with the server that owns it.
pub fn all_records(servers: &[&Simulation]) -> BTreeMap<Key, (usize, EntityRecord)> {
    let mut all = BTreeMap::new();
    for (s, sim) in servers.iter().enumerate() {
        for key in sim.keys() {
            let previous = all.insert(key, (s, sim.record(key).unwrap()));
            assert!(previous.is_none(), "{key:?} owned by both servers");
        }
    }
    all
}

/// Who should own each entity now: walkers and bullets by side, links with
/// the endpoint of smaller key (or stay where they are if an endpoint is
/// gone: the link then despawns itself next tick).
pub fn desired_owners(all: &BTreeMap<Key, (usize, EntityRecord)>) -> BTreeMap<Key, usize> {
    let mut owners: BTreeMap<Key, usize> = BTreeMap::new();
    for (&key, (_, record)) in all {
        if let Some(pos) = record.get::<Pos>() {
            owners.insert(key, side(pos));
        }
    }
    for (&key, (current, record)) in all {
        if let Some(link) = record.get::<Link>() {
            let (a, b) = (Key(link.a), Key(link.b));
            let owner = match (owners.get(&a), owners.get(&b)) {
                (Some(&oa), Some(&ob)) => relation_owner(a, oa, b, ob),
                _ => *current,
            };
            owners.insert(key, owner);
        }
    }
    owners
}

/// The exchange after a tick: hand-overs, then border copies. Returns
/// (hand-overs, links whose endpoints are on different servers).
pub fn exchange(servers: &mut [Simulation; 2]) -> (usize, usize) {
    let all = all_records(&[&servers[0], &servers[1]]);
    let owners = desired_owners(&all);
    let mut handed = 0;
    for (&key, &(current, _)) in &all {
        let want = owners[&key];
        if want != current {
            let record = servers[current].take(key).unwrap();
            servers[want].insert(&record).unwrap();
            handed += 1;
        }
    }

    // Border copies for server s: what is near the border, the links of
    // its walkers, and the endpoints of its links.
    let mut split_links = 0;
    for (s, server) in servers.iter_mut().enumerate() {
        let mut wanted: BTreeSet<Key> = BTreeSet::new();
        for (&key, (_, record)) in &all {
            if owners[&key] == s {
                if let Some(link) = record.get::<Link>() {
                    wanted.insert(Key(link.a));
                    wanted.insert(Key(link.b));
                }
                if let Some(tether) = record.get::<Tether>() {
                    wanted.insert(Key(tether.link));
                }
            } else if record.get::<Pos>().is_some_and(|p| p.x.abs() <= BAND) {
                wanted.insert(key);
            }
        }
        let ghosts: Vec<EntityRecord> = wanted
            .into_iter()
            .filter(|k| owners.get(k).is_some_and(|&o| o != s))
            .map(|k| all[&k].1.clone())
            .collect();
        server.set_ghosts(&ghosts).unwrap();
    }
    for (_, record) in all.values() {
        if let Some(link) = record.get::<Link>() {
            let (oa, ob) = (owners.get(&Key(link.a)), owners.get(&Key(link.b)));
            if oa.is_some() && ob.is_some() && oa != ob {
                split_links += 1;
            }
        }
    }
    (handed, split_links)
}

/// Each entity by key, with the server that owns it removed.
pub fn state(all: &BTreeMap<Key, (usize, EntityRecord)>) -> BTreeMap<Key, EntityRecord> {
    all.iter().map(|(k, (_, r))| (*k, r.clone())).collect()
}

