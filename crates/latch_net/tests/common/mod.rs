//! Runs a scene on one server and on several, each on its own thread and
//! joined by the exchange, and compares them tick by tick.
#![allow(dead_code)]

pub mod golden;
pub mod grains;
#[path = "../../../latch_core/tests/common/logic_game.rs"]
pub mod logic_game;
#[path = "../../../latch_core/tests/common/mixed_scene.rs"]
pub mod mixed_scene;
#[path = "../../../latch_core/tests/common/sand_scene.rs"]
pub mod sand_scene;

use latch_core::ecs::{Component, EntityBuilder, PageBudget};
use latch_core::scheduler::{Schedule, Simulation, ROLLBACK_TICKS};
use latch_core::{Game, Key};
use latch_net::exchange::{BorderExchange, Traffic};
use latch_net::in_process;
use latch_net::placed::{Place, Placed};
use latch_net::territory::Territory;
use latch_net::NodeId;
use std::collections::BTreeMap;

impl Placed for sand_scene::Pos {
    fn place(&self) -> Place {
        Place::point(self.x, self.z)
    }
}
impl Placed for logic_game::Pos {
    fn place(&self) -> Place {
        Place::point(self.x, self.y)
    }
}

/// An input for `tick`, given to server `to` (modulo their number) before it runs `tick + late`.
#[derive(Clone, Copy, Debug)]
pub struct Given<T> {
    pub tick: u64,
    pub key: Key,
    pub value: T,
    pub late: u64,
    pub to: usize,
}

pub type Scene = Vec<(Key, EntityBuilder)>;

pub struct Case<'a, T> {
    pub scene: &'a (dyn Fn() -> Scene + Sync),
    pub schedule: &'a (dyn Fn() -> Schedule + Sync),
    pub inputs: Vec<Given<T>>,
    pub ticks: u64,
}

/// What a server owned after a tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub hash: u64,
    pub keys: Vec<Key>,
}

/// Every tick as it ran first and as it ran last.
#[derive(Default)]
pub struct Log {
    pub first: BTreeMap<u64, Seen>,
    pub settled: BTreeMap<u64, Seen>,
}
impl Log {
    fn note(&mut self, tick: u64, sim: &Simulation) {
        let seen = Seen {
            hash: sim.state_hash(),
            keys: sim.keys(),
        };
        self.first.entry(tick).or_insert_with(|| seen.clone());
        self.settled.insert(tick, seen);
    }
}

pub struct Ran {
    pub log: Log,
    pub game: Game,
    pub traffic: Traffic,
}

pub const SEED: u64 = 0xC0FFEE;

impl<T: Component + Copy + Send + Sync> Case<'_, T> {
    fn length(&self) -> u64 {
        self.ticks + ROLLBACK_TICKS + 1
    }

    /// One server, every input on time.
    pub fn alone(&self) -> Ran {
        self.one_server(false)
    }

    /// One server that gets the late inputs late and rolls back for them.
    pub fn alone_with_rollback(&self) -> Ran {
        self.one_server(true)
    }

    fn one_server(&self, late: bool) -> Ran {
        let mut game = Game::from_simulation(Simulation::new((self.schedule)(), SEED));
        for (key, entity) in (self.scene)() {
            game.spawn(key, entity).unwrap();
        }
        let mut log = Log::default();
        for now in 0..self.length() {
            for i in &self.inputs {
                if i.tick + if late { i.late } else { 0 } == now {
                    game.input_at(i.tick, i.key, i.value).unwrap();
                }
            }
            game.step_observed(|_, _| {}, |tick, sim| log.note(tick, sim))
                .unwrap();
        }
        Ran {
            log,
            game,
            traffic: Traffic::default(),
        }
    }

    /// Servers `NodeId(0)` to `NodeId(servers - 1)`. Entity number n of the
    /// scene is spawned on server n % servers, wherever it is: the first
    /// exchange brings it home.
    pub fn split(&self, servers: usize, territory: &Territory) -> Vec<Ran> {
        let nodes: Vec<NodeId> = (0..servers as u64).map(NodeId).collect();
        let run = |(me, links)| self.serve(me, servers, territory, links);
        std::thread::scope(|scope| {
            let ends = in_process::mesh(&nodes).into_iter().enumerate();
            let threads: Vec<_> = ends.map(|end| scope.spawn(move || run(end))).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        })
    }

    fn serve(
        &self,
        me: usize,
        servers: usize,
        territory: &Territory,
        links: Vec<(NodeId, in_process::PeerSide)>,
    ) -> Ran {
        // Pages of another size on every server: rows are nowhere the same.
        let budget = match me {
            0 => PageBudget::detect(),
            n => logic_game::small_pages(64 * n),
        };
        let sim = Simulation::with_page_budget((self.schedule)(), SEED, budget);
        let mut game = Game::from_simulation(sim);
        for (n, (key, entity)) in (self.scene)().into_iter().enumerate() {
            if n % servers == me {
                game.spawn(key, entity).unwrap();
            }
        }
        let exchange = BorderExchange::new(NodeId(me as u64), territory.clone(), links);
        let meter = exchange.traffic();
        game.join(exchange);
        let mut log = Log::default();
        for now in 0..self.length() {
            for i in &self.inputs {
                if i.to % servers == me && i.tick + i.late == now {
                    game.input_at(i.tick, i.key, i.value).unwrap();
                }
            }
            game.step_observed(|_, _| {}, |tick, sim| log.note(tick, sim))
                .unwrap();
        }
        Ran {
            log,
            game,
            traffic: meter.read(),
        }
    }
}

/// The first tick at which the servers together were not the one server.
/// Panics if an entity had two owners or none in any tick.
pub fn first_difference(alone: &Ran, split: &[Ran]) -> Option<u64> {
    let mut differs = None;
    for (&tick, one) in &alone.log.settled {
        let parts: Vec<&Seen> = split.iter().map(|s| &s.log.settled[&tick]).collect();
        let mut keys: Vec<Key> = parts.iter().flat_map(|p| p.keys.clone()).collect();
        keys.sort_unstable();
        assert!(
            keys.windows(2).all(|w| w[0] != w[1]),
            "tick {tick}: an entity with two owners"
        );
        let hash = parts.iter().fold(0u64, |h, p| h.wrapping_add(p.hash));
        if hash == one.hash {
            assert_eq!(keys, one.keys, "tick {tick}: same hash, other entities");
        } else if differs.is_none() {
            differs = Some(tick);
        }
    }
    differs
}

/// The server that owned `key` during each tick.
pub fn owners(split: &[Ran], key: Key, log: impl Fn(&Log) -> &BTreeMap<u64, Seen>) -> Vec<usize> {
    let ticks = log(&split[0].log).keys();
    let owner = |tick: &u64| {
        let mut holders = split.iter().enumerate();
        let has = |ran: &Ran| log(&ran.log)[tick].keys.binary_search(&key).is_ok();
        holders.find(|(_, ran)| has(ran)).expect("an owner").0
    };
    ticks.map(owner).collect()
}

pub fn changes(owners: &[usize]) -> usize {
    owners.windows(2).filter(|w| w[0] != w[1]).count()
}
