//! Proof 1: the same scene and inputs give the same state hash, tick by
//! tick, with 1, 2 and 8 threads, with the entities created in shuffled
//! order, with entity slots reused in another pattern, and with small
//! pages (many pages per archetype). The hash is by stable key, so it does
//! not see rows, slots or archetype order.

mod common;

use common::logic_game::*;
use latch_core::ecs::PageBudget;
use latch_core::scheduler::Simulation;

const WALKERS: usize = 3_000;
const TETHERS: usize = 6;
const TICKS: u64 = 80;

fn run(threads: usize, shuffled: bool, budget: PageBudget, churn: usize) -> (Vec<u64>, usize) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let mut entities = scene(WALKERS, TETHERS);
        if shuffled {
            entities = shuffle(entities, 0xD1CE);
        }
        let mut sim: Simulation = build(entities, budget, churn);
        let mut hashes = Vec::new();
        for t in 0..TICKS {
            sim.tick(&inputs(t, WALKERS)).unwrap();
            hashes.push(sim.state_hash());
        }
        (hashes, sim.entity_count())
    })
}

#[test]
fn same_hashes_for_threads_creation_order_slots_and_pages() {
    let (reference, count) = run(1, false, PageBudget::detect(), 0);
    assert!(count > WALKERS, "bullets should be alive: {count} entities");
    let cases = [
        (2, false, PageBudget::detect(), 0),
        (8, false, PageBudget::detect(), 0),
        (1, true, PageBudget::detect(), 0),
        (8, true, PageBudget::detect(), 0),
        (8, true, small_pages(64), 0),
        (2, false, small_pages(64), 500),
        (8, true, PageBudget::detect(), 500),
    ];
    for (threads, shuffled, budget, churn) in cases {
        let (hashes, _) = run(threads, shuffled, budget, churn);
        let first_diff = hashes.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(
            first_diff, None,
            "{threads} threads, shuffled {shuffled}, churn {churn}, page budget {} bytes: first differing tick {first_diff:?}",
            budget.l2_bytes
        );
    }
    println!(
        "{TICKS} ticks, {count} entities at the end, final hash {:016x}",
        reference[TICKS as usize - 1]
    );
}

#[test]
fn hashes_change_when_the_inputs_change() {
    // Guard against a hash that ignores the state.
    let mut a = build(scene(200, 2), PageBudget::detect(), 0);
    let mut b = build(scene(200, 2), PageBudget::detect(), 0);
    a.tick(&inputs(0, 200)).unwrap();
    b.tick(&inputs(1, 200)).unwrap();
    assert_ne!(a.state_hash(), b.state_hash());
}
