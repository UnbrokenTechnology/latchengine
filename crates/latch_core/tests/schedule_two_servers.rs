//! Proof 3: two servers in one process, each owning one half of the world
//! (x < 0 and x >= 0), exchange hand-overs and border copies after every
//! tick, and together match one server holding everything, tick by tick:
//! the same entities by key with the same bytes.
//!
//! The scene has walkers crossing x = 0 (hand-overs), bullets spawned on
//! one side flying to the other, and tethers: relation entities between a
//! walker on each side, owned by the server of the endpoint with the smaller
//! key (`relation_owner`). The owner computes the pull and decides alone when
//! the tether breaks; each endpoint's server reads the result from its
//! border copy of the relation.

mod common;

use common::logic_game::*;
use common::logic_pair::*;
use latch_core::ecs::PageBudget;
use latch_core::scheduler::{Key, Simulation};
use std::collections::{BTreeMap, BTreeSet};

const WALKERS: usize = 2_500;
const TETHERS: usize = 8;
const TICKS: u64 = 120;

#[test]
fn two_servers_match_one_tick_by_tick() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        let entities = scene(WALKERS, TETHERS);
        let mut single = build(entities, PageBudget::detect(), 0);

        // Split the same scene: each server spawns what it owns (shuffled,
        // so rows differ from the single server too), then one exchange.
        let mut servers = [
            Simulation::with_page_budget(schedule(), 0xC0FFEE, PageBudget::detect()),
            Simulation::with_page_budget(schedule(), 0xC0FFEE, small_pages(128)),
        ];
        for (key, builder) in shuffle(scene(WALKERS, TETHERS), 99) {
            // Start everything on server 0; the first exchange moves it.
            servers[0].spawn(key, builder).unwrap();
        }
        exchange(&mut servers);

        let (mut handed_total, mut split_ticks, mut max_ghosts) = (0, 0, 0);
        let mut tether_owners: BTreeMap<Key, BTreeSet<usize>> = BTreeMap::new();
        let mut walker_crossings = 0;
        let mut last_side: BTreeMap<Key, usize> = BTreeMap::new();
        for t in 0..TICKS {
            let inputs = inputs(t, WALKERS);
            single.tick(&inputs).unwrap();
            for server in servers.iter_mut() {
                server.tick(&inputs).unwrap();
            }

            // Compare before the exchange: what each server computed alone.
            let split = all_records(&[&servers[0], &servers[1]]);
            let one = all_records(&[&single]);
            let (a, b) = (state(&split), state(&one));
            if a != b {
                let only_split: Vec<_> = a.keys().filter(|k| !b.contains_key(k)).take(5).collect();
                let only_one: Vec<_> = b.keys().filter(|k| !a.contains_key(k)).take(5).collect();
                let differing: Vec<_> = a.iter().filter(|(k, r)| b.get(k).is_some_and(|o| o != *r)).map(|(k, _)| k).take(5).collect();
                panic!("tick {t}: split world differs. only split {only_split:?}, only single {only_one:?}, differing {differing:?}");
            }
            assert_eq!(
                servers[0].state_hash().wrapping_add(servers[1].state_hash()),
                single.state_hash(),
                "tick {t}: hashes differ"
            );
            for (key, (s, record)) in &split {
                if record.get::<Tether>().is_some() || record.get::<Thrust>().is_some() {
                    if let Some(prev) = last_side.insert(*key, *s) {
                        walker_crossings += usize::from(prev != *s);
                    }
                }
                if record.get::<Link>().is_some() {
                    tether_owners.entry(*key).or_default().insert(*s);
                }
            }

            let (handed, split_links) = exchange(&mut servers);
            handed_total += handed;
            split_ticks += usize::from(split_links > 0);
            max_ghosts = max_ghosts.max(servers[0].ghost_count().max(servers[1].ghost_count()));
        }
        let links_left = (0..TETHERS).filter(|&n| single.contains(link_key(n))).count();
        let moved_links = tether_owners.values().filter(|o| o.len() > 1).count();
        println!(
            "{TICKS} ticks: {handed_total} hand-overs, {walker_crossings} walker crossings, \
             {split_ticks} ticks with a tether across the border, {moved_links} tethers changed \
             owner, {} of {TETHERS} tethers broke, up to {max_ghosts} border copies, \
             entities {} + {} = {}",
            TETHERS - links_left,
            servers[0].entity_count(),
            servers[1].entity_count(),
            single.entity_count()
        );
        assert!(walker_crossings > 0, "no walker crossed the border");
        assert!(handed_total > walker_crossings, "bullets should be handed over too");
        assert!(split_ticks > TICKS as usize / 2, "tethers should cross the border most of the time");
        assert!(servers[0].entity_count() > 0 && servers[1].entity_count() > 0);
    });
}
