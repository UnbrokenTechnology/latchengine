//! Proof 2: save, run on, restore, re-run: the re-run gives the same hash
//! at every tick, in the same simulation and in a fresh one, with another
//! thread count. This is what rollback and re-simulation need: a tick is a
//! function of the saved state and that tick's inputs only.

mod common;

use common::logic_game::*;
use latch_core::ecs::PageBudget;
use latch_core::scheduler::{Simulation, Snapshot};

const WALKERS: usize = 2_000;
const SAVE_AT: u64 = 25;
const END: u64 = 90;

fn run_to(sim: &mut Simulation, end: u64) -> Vec<u64> {
    let mut hashes = Vec::new();
    while sim.tick_number() < end {
        let t = sim.tick_number();
        sim.tick(&inputs(t, WALKERS)).unwrap();
        hashes.push(sim.state_hash());
    }
    hashes
}

fn in_pool<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(f)
}

#[test]
fn restore_and_rerun_gives_the_same_hashes() {
    let (snapshot, first, end_snapshot) = in_pool(8, || {
        let mut sim = build(shuffle(scene(WALKERS, 5), 7), PageBudget::detect(), 0);
        run_to(&mut sim, SAVE_AT);
        let snapshot: Snapshot = sim.save();
        let first = run_to(&mut sim, END);
        // Same simulation, rolled back.
        sim.restore(&snapshot).unwrap();
        assert_eq!(sim.tick_number(), SAVE_AT);
        let again = run_to(&mut sim, END);
        assert_eq!(first, again, "re-run in the same simulation differs");
        (snapshot, first, sim.save())
    });
    assert_eq!(snapshot.tick(), SAVE_AT);
    assert!(snapshot.entity_count() > WALKERS);

    // A fresh simulation (other slots, other thread count, small pages).
    for (threads, budget) in [(1, PageBudget::detect()), (2, small_pages(64))] {
        let (hashes, end) = in_pool(threads, || {
            let mut sim = Simulation::with_page_budget(schedule(), 12_345, budget);
            sim.restore(&snapshot).unwrap();
            let hashes = run_to(&mut sim, END);
            (hashes, sim.save())
        });
        assert_eq!(
            hashes, first,
            "{threads} threads: re-run from the snapshot differs"
        );
        assert_eq!(end.tick(), end_snapshot.tick());
        assert_eq!(end.entity_count(), end_snapshot.entity_count());
    }
}

#[test]
fn restore_keeps_row_order() {
    // A snapshot restored and saved again is byte-identical: rows, layout,
    // tick and seed survive, so even row-order-dependent code replays.
    let mut sim = build(shuffle(scene(500, 2), 3), small_pages(64), 100);
    run_to(&mut sim, 10);
    let saved = sim.save();
    let mut other = Simulation::with_page_budget(schedule(), 1, small_pages(64));
    other.restore(&saved).unwrap();
    assert_eq!(other.save(), saved);
    assert_eq!(other.state_hash(), sim.state_hash());
}
