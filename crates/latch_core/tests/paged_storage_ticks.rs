//! The paged storage under the scheduler (issue #19): structural changes
//! made by systems during a tick, archetype moves that keep the entity's
//! `Key`, and save/restore, all on archetypes that span many pages.
//!
//! The expected results are computed by a plain model of the game rules,
//! not read back from the engine: spawns and despawns recorded by systems
//! are applied at the end of the tick, every row is visited once per tick in
//! tiles that never exceed a page, and the outcome does not depend on the
//! thread count or the page size.

use latch_core::define_component;
use latch_core::ecs::{Component, EntityBuilder, PageBudget};
use latch_core::scheduler::{AccessError, Chunk, Key, Schedule, Simulation, System, TickInputs};
use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Tag {
    value: u64,
}
define_component!(Tag, 19_101, "PagedTicksTag");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Extra {
    value: u64,
}
define_component!(Extra, 19_102, "PagedTicksExtra");

fn budget(bytes: usize) -> PageBudget {
    PageBudget::with_l2_bytes(NonZeroUsize::new(bytes).unwrap())
}

/// Key (8) + Tag (8) + entity id (4) = 20 bytes: 128 bytes gives 4 rows per
/// page, so a few hundred entities span ~100 pages.
fn tiny_pages() -> PageBudget {
    budget(128)
}

// Game rules, shared by the systems and the model.
fn dies(value: u64, tick: u64) -> bool {
    (value ^ tick).is_multiple_of(7)
}
fn breeds(value: u64, tick: u64) -> bool {
    value % 5 == tick % 5
}
fn child_value(value: u64, tick: u64) -> u64 {
    value.wrapping_mul(31).wrapping_add(tick) % 10_007
}

type Seen = Arc<Mutex<Vec<(Key, usize)>>>;

/// One row system: records which keys it saw (and its tile length), and
/// records despawns and spawns by the rules above.
fn life_system(seen: Seen) -> System {
    System::new("life")
        .reads::<Tag>()
        .each(move |c: &Chunk<'_>| -> Result<(), AccessError> {
            let keys = c.keys()?;
            let tags = c.read::<Tag>()?;
            let tick = c.info().tick;
            {
                let mut seen = seen.lock().unwrap();
                seen.extend(keys.iter().map(|k| (*k, c.len())));
            }
            for (row, (key, tag)) in keys.iter().zip(tags).enumerate() {
                if dies(tag.value, tick) {
                    c.despawn(row)?;
                }
                if breeds(tag.value, tick) {
                    c.spawn(
                        Key::derive(*key, tick, 0),
                        EntityBuilder::new().with(Tag {
                            value: child_value(tag.value, tick),
                        }),
                    )?;
                }
            }
            Ok(())
        })
}

fn new_sim(page_budget: PageBudget, seen: Seen, count: u64) -> Simulation {
    let schedule = Schedule::build(vec![life_system(seen)]).unwrap();
    let mut sim = Simulation::with_page_budget(schedule, 0x19, page_budget);
    for i in 0..count {
        sim.spawn(
            Key(i + 1),
            EntityBuilder::new().with(Tag {
                value: i * 13 % 1_000,
            }),
        )
        .unwrap();
    }
    sim
}

fn state(sim: &Simulation) -> BTreeMap<Key, u64> {
    sim.keys()
        .into_iter()
        .map(|k| (k, sim.get::<Tag>(k).unwrap().value))
        .collect()
}

/// The model: one tick of the rules over a plain map.
fn model_tick(model: &BTreeMap<Key, u64>, tick: u64) -> BTreeMap<Key, u64> {
    let mut next = BTreeMap::new();
    for (&key, &value) in model {
        if !dies(value, tick) {
            next.insert(key, value);
        }
    }
    for (&key, &value) in model {
        if breeds(value, tick) {
            let child = Key::derive(key, tick, 0);
            assert!(next.insert(child, child_value(value, tick)).is_none());
        }
    }
    next
}

fn smallest_page(sim: &Simulation) -> usize {
    sim.world()
        .archetypes()
        .map(|(_, s)| s.rows_per_page())
        .min()
        .unwrap()
}

#[test]
fn systems_see_every_row_once_per_tick_and_structural_changes_apply_at_tick_end() {
    let seen: Seen = Arc::default();
    let mut sim = new_sim(tiny_pages(), seen.clone(), 400);
    let mut model = state(&sim);
    let rpp = smallest_page(&sim);
    assert!(
        sim.entity_count() > rpp * 50,
        "the archetype must span many pages"
    );

    for tick in 0..40 {
        seen.lock().unwrap().clear();
        let before: Vec<Key> = sim.keys();
        sim.tick(&TickInputs::new()).unwrap();

        // Every row of the tick's start, once, in tiles no longer than a page.
        // Rows spawned this tick were not visited; rows despawned were.
        let mut visited: Vec<(Key, usize)> = std::mem::take(&mut *seen.lock().unwrap());
        assert!(
            visited.iter().all(|&(_, len)| len >= 1 && len <= rpp),
            "tick {tick}: tile crosses a page"
        );
        visited.sort_unstable();
        let visited: Vec<Key> = visited.into_iter().map(|(k, _)| k).collect();
        assert_eq!(visited, before, "tick {tick}: rows visited");

        model = model_tick(&model, tick);
        assert_eq!(
            state(&sim),
            model,
            "tick {tick}: world differs from the model"
        );
        assert_eq!(sim.world().live_entity_count(), model.len());
        let rows: usize = sim
            .world()
            .archetypes()
            .map(|(_, s)| s.entity_count())
            .sum();
        assert_eq!(rows, model.len(), "tick {tick}: storage rows");
    }
    assert!(
        !model.is_empty(),
        "the scene died out; the test proves less"
    );
}

/// Enough rows that the scheduler spreads a stage's tiles over threads: it
/// runs stages of fewer than 4,096 rows on the calling thread.
const PARALLEL_ENTITIES: u64 = 20_000;

fn run_ticks(
    threads: usize,
    page_budget: PageBudget,
    ticks: u64,
) -> Vec<(u64, BTreeMap<Key, u64>)> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let mut sim = new_sim(page_budget, Arc::default(), PARALLEL_ENTITIES);
        (0..ticks)
            .map(|_| {
                sim.tick(&TickInputs::new()).unwrap();
                (sim.state_hash(), state(&sim))
            })
            .collect()
    })
}

#[test]
fn tick_results_do_not_depend_on_threads_or_page_size() {
    let reference = run_ticks(1, tiny_pages(), 30);
    assert!(
        reference.iter().all(|(_, state)| state.len() > 4_096),
        "too few rows to run in parallel; the test proves less"
    );
    for (threads, page_budget) in [
        (4, tiny_pages()),
        (8, budget(1_024)),
        (2, PageBudget::detect()),
    ] {
        let other = run_ticks(threads, page_budget, 30);
        let first_diff = other.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(
            first_diff, None,
            "{threads} threads, {} byte pages",
            page_budget.l2_bytes
        );
    }
}

#[test]
fn archetype_moves_through_take_and_insert_keep_key_and_values() {
    // Adding or removing a component the way the engine supports it today:
    // take the entity's record, change its component set, insert it again.
    let mut sim = new_sim(tiny_pages(), Arc::default(), 120);
    let mut expected: BTreeMap<Key, (u64, Option<u64>)> = state(&sim)
        .into_iter()
        .map(|(k, v)| (k, (v, None)))
        .collect();

    for round in 0..4u64 {
        let keys: Vec<Key> = expected.keys().copied().collect();
        for (i, key) in keys.into_iter().enumerate() {
            if !(i as u64 + round).is_multiple_of(3) {
                continue;
            }
            let mut record = sim.take(key).unwrap();
            let entry = expected.get_mut(&key).unwrap();
            if entry.1.is_some() {
                record.components.retain(|(id, _)| *id != Extra::id());
                entry.1 = None;
            } else {
                let extra = Extra {
                    value: key.0 * 100 + round,
                };
                record
                    .components
                    .push((Extra::id(), extra.value.to_ne_bytes().to_vec()));
                record.components.sort_by_key(|(id, _)| *id);
                entry.1 = Some(extra.value);
            }
            sim.insert(&record).unwrap();
        }
        assert_eq!(sim.entity_count(), expected.len());
        for (&key, &(value, extra)) in &expected {
            assert_eq!(sim.get::<Tag>(key).map(|t| t.value), Some(value), "{key:?}");
            assert_eq!(sim.get::<Extra>(key).map(|e| e.value), extra, "{key:?}");
        }
        let rows: usize = sim
            .world()
            .archetypes()
            .map(|(_, s)| s.entity_count())
            .sum();
        assert_eq!(
            rows,
            expected.len(),
            "round {round}: rows left behind by moves"
        );
    }
    let with_extra = expected.values().filter(|(_, x)| x.is_some()).count();
    assert!(
        with_extra > 0 && with_extra < expected.len(),
        "both archetypes populated"
    );
    let pages_with_extra = sim
        .world()
        .archetypes_with(Extra::id())
        .iter()
        .map(|a| sim.world().storage(*a).unwrap().columns()[0].page_count())
        .sum::<usize>();
    assert!(
        pages_with_extra > 1,
        "the moved-to archetype spans several pages"
    );
}

#[test]
fn save_and_restore_across_pages_continue_identically() {
    let mut sim = new_sim(tiny_pages(), Arc::default(), 250);
    for _ in 0..10 {
        sim.tick(&TickInputs::new()).unwrap();
    }
    let snapshot = sim.save();
    let saved_state = state(&sim);
    let saved_hash = sim.state_hash();

    let mut continued = Vec::new();
    for _ in 0..15 {
        sim.tick(&TickInputs::new()).unwrap();
        continued.push((sim.state_hash(), state(&sim)));
    }

    sim.restore(&snapshot).unwrap();
    assert_eq!(state(&sim), saved_state);
    assert_eq!(sim.state_hash(), saved_hash);
    let rows: usize = sim
        .world()
        .archetypes()
        .map(|(_, s)| s.entity_count())
        .sum();
    assert_eq!(rows, saved_state.len());
    let replayed: Vec<_> = (0..15)
        .map(|_| {
            sim.tick(&TickInputs::new()).unwrap();
            (sim.state_hash(), state(&sim))
        })
        .collect();
    assert_eq!(replayed, continued, "restore must replay the same ticks");
}
