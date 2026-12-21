//! Proof for rollback on two servers: both servers keep a history, a late
//! intent takes both back to its tick, and they run forward again with the
//! exchange (hand-overs and border copies) after every tick. Together they
//! match, at every tick, one server that got every intent on time.
//!
//! The late intents push walkers that sit at the border and are tethered
//! to a walker on the other server, so the spans run again hold border
//! crossings, bullets handed over and tethers owned across the border.

mod common;

use common::logic_game::*;
use common::logic_pair::*;
use latch_core::ecs::PageBudget;
use latch_core::scheduler::{History, Simulation, TickInputs, ROLLBACK_TICKS};
use std::collections::BTreeMap;

const WALKERS: usize = 1_200;
const TETHERS: usize = 8;
const TICKS: u64 = 110;

#[derive(Clone, Copy, Debug)]
struct Intent {
    tick: u64,
    walker: usize,
    thrust: Thrust,
    late: u64,
}

/// A few intents per tick; every other one steers a tethered walker at
/// the border, the rest any walker.
fn stream(seed: u64) -> Vec<Intent> {
    let mut next = lcg(seed);
    let mut out = Vec::new();
    for tick in 0..TICKS - ROLLBACK_TICKS - 2 {
        let mut used = Vec::new();
        for n in 0..next(4) {
            let walker = if n % 2 == 0 {
                next(2 * TETHERS as u64) as usize
            } else {
                next(WALKERS as u64) as usize
            };
            // The scene's own inputs set a seventh of the walkers each tick.
            if used.contains(&walker) || (walker as u64 + tick).is_multiple_of(7) {
                continue;
            }
            used.push(walker);
            // Hard towards the border, so that walkers cross it.
            let towards = if walker % 2 == 0 { 8 } else { -8 };
            out.push(Intent {
                tick,
                walker,
                thrust: Thrust {
                    x: if next(3) == 0 { -towards } else { towards },
                    y: next(17) as i32 - 8,
                },
                late: next(ROLLBACK_TICKS + 1),
            });
        }
    }
    out
}

/// The inputs of tick `t` as far as they have arrived.
fn inputs_of(t: u64, extra: &Intents) -> TickInputs {
    let mut all = inputs(t, WALKERS);
    for (&walker, &thrust) in extra.get(&t).into_iter().flatten() {
        all.set(walker_key(walker), thrust);
    }
    all
}

/// Per tick, the thrust each walker asked for.
type Intents = BTreeMap<u64, BTreeMap<usize, Thrust>>;

#[test]
fn a_late_intent_on_two_servers_matches_one_server_on_time() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        for seed in [3, 11, 2026] {
            late_on_two_servers(seed);
        }
    });
}

fn late_on_two_servers(seed: u64) {
    let intents = stream(seed);
    assert!(intents.iter().any(|i| i.late == ROLLBACK_TICKS));

    // One server, every intent on time.
    let mut on_time = Intents::new();
    for i in &intents {
        on_time
            .entry(i.tick)
            .or_default()
            .insert(i.walker, i.thrust);
    }
    let mut single = build(scene(WALKERS, TETHERS), PageBudget::detect(), 0);
    let mut reference = Vec::new();
    for t in 0..TICKS {
        single.tick(&inputs_of(t, &on_time)).unwrap();
        reference.push((single.state_hash(), state(&all_records(&[&single]))));
    }

    // Two servers, intents as they arrive.
    let mut arrivals: BTreeMap<u64, Vec<Intent>> = BTreeMap::new();
    for i in &intents {
        arrivals.entry(i.tick + i.late).or_default().push(*i);
    }
    let mut servers = [
        Simulation::with_page_budget(schedule(), 0xC0FFEE, PageBudget::detect()),
        Simulation::with_page_budget(schedule(), 0xC0FFEE, small_pages(128)),
    ];
    for (key, builder) in shuffle(scene(WALKERS, TETHERS), 99) {
        servers[0].spawn(key, builder).unwrap();
    }
    exchange(&mut servers);
    let mut histories = [History::new(), History::new()];
    let mut log = Intents::new();
    let mut hashes: BTreeMap<u64, u64> = BTreeMap::new();
    let (mut rollbacks, mut rerun, mut handed_again, mut split_again) = (0, 0u64, 0, 0);
    let mut late_on = [0usize; 2];

    for now in 0..TICKS {
        // Every server is given the same intents, as it is the same inputs.
        let mut from = now;
        for i in arrivals.remove(&now).unwrap_or_default() {
            assert!(histories[0].holds(i.tick) || i.tick == now, "{i:?}");
            log.entry(i.tick).or_default().insert(i.walker, i.thrust);
            if i.tick < now {
                let owner = usize::from(!servers[0].contains(walker_key(i.walker)));
                late_on[owner] += 1;
            }
            from = from.min(i.tick);
        }
        let again = from < now;
        if again {
            rollbacks += 1;
            rerun += now - from;
            for (server, history) in servers.iter_mut().zip(&mut histories) {
                history.rewind(server, from).unwrap();
                assert_eq!(server.tick_number(), from);
            }
            // The kept states are those after the exchange of their tick:
            // nothing to hand over, the border copies are made again.
            let (handed, _) = exchange(&mut servers);
            assert_eq!(handed, 0);
        }
        for t in from..=now {
            for (server, history) in servers.iter().zip(&mut histories) {
                history.record(server);
            }
            let inputs = inputs_of(t, &log);
            for server in servers.iter_mut() {
                server.tick(&inputs).unwrap();
            }
            hashes.insert(
                t,
                servers[0]
                    .state_hash()
                    .wrapping_add(servers[1].state_hash()),
            );
            if t == now {
                // The present tick: compare the whole state, entity by entity.
                let split = state(&all_records(&[&servers[0], &servers[1]]));
                if again || now % 10 == 0 {
                    let wanted = single_at(&reference, now, &log, &on_time);
                    if let Some(wanted) = wanted {
                        assert_eq!(split, *wanted, "seed {seed}: tick {now}");
                    }
                }
            }
            let (handed, split_links) = exchange(&mut servers);
            if t < now {
                handed_again += handed;
                split_again += usize::from(split_links > 0);
            }
        }
        // A tick that 16 later ticks have followed is final.
        if now >= ROLLBACK_TICKS {
            let t = now - ROLLBACK_TICKS;
            assert_eq!(hashes[&t], reference[t as usize].0, "seed {seed}: tick {t}");
        }
    }
    for (t, (hash, _)) in reference.iter().enumerate() {
        assert_eq!(
            hashes[&(t as u64)],
            *hash,
            "seed {seed}: tick {t} at the end"
        );
    }
    let split = state(&all_records(&[&servers[0], &servers[1]]));
    assert_eq!(split, reference.last().unwrap().1);
    println!(
        "seed {seed}: {} intents, {rollbacks} rollbacks of both servers, {rerun} ticks run \
         again, {handed_again} hand-overs and {split_again} ticks with a tether across the \
         border inside them; late intents for server 0: {}, server 1: {}; entities {} + {}",
        intents.len(),
        late_on[0],
        late_on[1],
        servers[0].entity_count(),
        servers[1].entity_count()
    );
    assert!(rollbacks > 30);
    assert!(
        handed_again > 20,
        "entities must cross inside spans run again"
    );
    assert!(split_again > 20);
    assert!(late_on[0] > 0 && late_on[1] > 0);
    assert!(servers[0].entity_count() > 0 && servers[1].entity_count() > 0);
}

/// The reference state of tick `now`, when every intent up to it has
/// arrived (only then must the two servers show it already).
fn single_at<'a>(
    reference: &'a [(
        u64,
        BTreeMap<latch_core::Key, latch_core::scheduler::EntityRecord>,
    )],
    now: u64,
    log: &Intents,
    on_time: &Intents,
) -> Option<&'a BTreeMap<latch_core::Key, latch_core::scheduler::EntityRecord>> {
    let complete = (0..=now).all(|t| log.get(&t) == on_time.get(&t));
    complete.then(|| &reference[now as usize].1)
}
