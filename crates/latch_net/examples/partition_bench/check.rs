//! The proof that the counts are the engine's: the same bodies in real
//! `Game`s, one per server, joined by the real `BorderExchange`, which owns
//! cells by the table the rule gave for each tick. Every server must own,
//! hand over and copy exactly what was counted, in every tick, and together
//! they must hold the state one server alone has.

use crate::crowd::{Body, Plan};
use crate::scenario::{Phase, Scenario};
use crate::tally::Setup;
use crate::tiles::Tiles;
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Schedule, Simulation, System};
use latch_core::{define_component, Game, Key, Position};
use latch_net::authority::AuthorityMap;
use latch_net::exchange::BorderExchange;
use latch_net::in_process::mesh;
use latch_net::territory::Territory;
use latch_net::NodeId;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// With key and position: 52 bytes, as the bodies of `border_bench`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Places {
    home_x: i32,
    home_z: i32,
    slot_x: i32,
    slot_z: i32,
    joins: i32,
}
define_component!(
    Places {
        home_x,
        home_z,
        slot_x,
        slot_z,
        joins
    },
    "partition_bench.Places"
);
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Health {
    hp: i32,
    max: i32,
    cooldown: i32,
}
define_component!(Health { hp, max, cooldown }, "partition_bench.Health");

pub const BYTES: u64 = 52;

fn schedule(plan: Plan, first: u64) -> Schedule {
    let walk = System::new("walk")
        .reads::<Places>()
        .writes::<Position>()
        .each(move |rows| {
            let tick = first + rows.info().tick;
            let (keys, places) = (rows.keys()?, rows.read::<Places>()?);
            let at = rows.write::<Position>()?;
            for i in 0..rows.len() {
                let p = places[i];
                let body = Body {
                    key: keys[i].0,
                    at: [at[i].x, at[i].z],
                    home: [p.home_x, p.home_z],
                    slot: (p.joins != 0).then_some([p.slot_x, p.slot_z]),
                };
                [at[i].x, at[i].z] = plan.step(tick, &body);
            }
            Ok(())
        });
    Schedule::build(vec![walk]).expect("schedule")
}

fn game<'a>(plan: Plan, first: u64, bodies: impl Iterator<Item = &'a Body>) -> Game {
    let mut sim = Simulation::new(schedule(plan, first), plan.seed);
    for body in bodies {
        let slot = body.slot.unwrap_or_default();
        let entity = EntityBuilder::new()
            .with(Position {
                x: body.at[0],
                y: 0,
                z: body.at[1],
            })
            .with(Places {
                home_x: body.home[0],
                home_z: body.home[1],
                slot_x: slot[0],
                slot_z: slot[1],
                joins: body.slot.is_some().into(),
            })
            .with(Health {
                hp: 50,
                max: 100,
                cooldown: 0,
            });
        sim.spawn(Key(body.key), entity).expect("spawn");
    }
    Game::from_simulation(sim)
}

/// What a server, or all together, did in a tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Seen {
    owned: u64,
    handed: u64,
    held: u64,
    bytes: u64,
}

/// What to compare: `ticks` ticks from `from` (a tick, or the start of the
/// stay).
#[derive(Clone, Copy)]
pub struct Case {
    pub count: u64,
    pub seed: u64,
    pub tiles: Tiles,
    pub margin: i32,
    pub from: Option<u64>,
    pub ticks: u64,
    pub budget: u64,
}

pub fn check(case: Case, setup: Setup) {
    let Case {
        count,
        seed,
        tiles,
        margin,
        from,
        ticks,
        budget,
    } = case;
    let setup = Setup { field: 0, ..setup };
    let mut scenario = Scenario::new(count, seed, &[tiles], &[setup], budget);
    while match from {
        Some(tick) => scenario.tick < tick,
        None => scenario.phase < Phase::Stay,
    } {
        scenario.step(false);
    }
    // The state between two ticks, and who owns which cell then.
    let first = scenario.tick;
    let start = scenario.bodies.clone();
    let mut tables = vec![scenario.tallies[0].owners.of.clone()];
    let mut counted = Vec::new();
    while (counted.len() as u64) < ticks && !scenario.done() {
        let (tick, copies) = scenario.step(true)[0];
        tables.push(scenario.tallies[0].owners.of.clone());
        counted.push((
            scenario.tallies[0].loads.clone(),
            tick.handed,
            copies.expect("asked").held,
        ));
    }
    let (plan, ticks) = (scenario.plan, counted.len());
    drop(scenario);

    let tables = Arc::new(tables);
    let nodes: Vec<NodeId> = (0..setup.servers as u64).map(NodeId).collect();
    let links = mesh(&nodes);
    let seen: Vec<(Vec<Seen>, u64)> = std::thread::scope(|scope| {
        let servers: Vec<_> = links
            .into_iter()
            .enumerate()
            .map(|(me, links)| {
                let (tables, start) = (tables.clone(), &start);
                scope.spawn(move || {
                    let mine = |b: &&Body| {
                        let cell = tiles.grid.cell_of(b.at[0], b.at[1]);
                        usize::from(tables[0][tiles.index(cell)]) == me
                    };
                    let mut game = game(plan, first, start.iter().filter(mine));
                    let now = Arc::new(AtomicUsize::new(0));
                    let (clock, table) = (now.clone(), tables.clone());
                    let map = AuthorityMap::new(move |cell| {
                        NodeId(table[clock.load(Ordering::Relaxed)][tiles.index(cell)].into())
                    });
                    let territory = Territory::new(map, margin as u32).with_grid(tiles.grid);
                    // Other servers may still be putting their bodies in place.
                    let exchange = BorderExchange::new(NodeId(me as u64), territory, links)
                        .with_patience(std::time::Duration::from_secs(120));
                    let meter = exchange.traffic();
                    game.join(exchange);
                    let pool = rayon::ThreadPoolBuilder::new()
                        .num_threads(1)
                        .build()
                        .expect("pool");
                    pool.install(|| {
                        let mut seen = Vec::with_capacity(ticks);
                        // Step n starts with the state after n counted ticks.
                        for step in 0..=ticks {
                            now.store(step, Ordering::Relaxed);
                            let before = meter.read();
                            game.step().expect("step");
                            let after = meter.read();
                            if step > 0 {
                                seen.push(Seen {
                                    owned: game.simulation().entity_count() as u64,
                                    handed: after.handed_out - before.handed_out,
                                    held: after.copies_held - before.copies_held,
                                    bytes: after.bytes_out - before.bytes_out,
                                });
                            }
                        }
                        (seen, game.simulation().state_hash())
                    })
                })
            })
            .collect();
        servers
            .into_iter()
            .map(|s| s.join().expect("server"))
            .collect()
    });

    let mut total = Seen::default();
    let mut estimate = 0;
    for (n, (loads, handed, held)) in counted.iter().enumerate() {
        let mut all = Seen::default();
        for (server, (seen, _)) in seen.iter().enumerate() {
            assert_eq!(
                seen[n].owned, loads[server],
                "bodies of server {server}, step {n}"
            );
            all.handed += seen[n].handed;
            all.held += seen[n].held;
            all.bytes += seen[n].bytes;
        }
        assert_eq!(
            (all.handed, all.held),
            (*handed, *held),
            "handed over and copied, step {n}"
        );
        total.handed += all.handed;
        total.held += all.held;
        total.bytes += all.bytes;
        estimate += (handed + held) * BYTES;
    }
    let mut alone = game(plan, first, start.iter());
    for _ in 0..=ticks {
        alone.step().expect("step");
    }
    let together = seen
        .iter()
        .fold(0u64, |sum, (_, hash)| sum.wrapping_add(*hash));
    assert_eq!(
        together,
        alone.simulation().state_hash(),
        "the state of one server"
    );
    println!(
        "ok: {count} bodies, {} servers, {} m cells, {}, seed {seed}, ticks {first}..{}: \
         {} handed over, {} copies, {} bytes sent ({} counted as {BYTES} a body)",
        setup.servers,
        tiles.metres,
        setup.rule.name(),
        first + ticks as u64,
        total.handed,
        total.held,
        total.bytes,
        estimate
    );
}
