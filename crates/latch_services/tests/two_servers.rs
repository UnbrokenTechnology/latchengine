//! Two authoritative servers on their own threads and clocks, each with its
//! own client, share the default game.

use latch_core::character::CharacterSettings;
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Schedule, Simulation, System, View, ROLLBACK_TICKS};
use latch_core::{game::movement, Game, Key, LevelBox, Position, Velocity};
use latch_net::authority::AuthorityMap;
use latch_net::exchange::{BorderExchange, TrafficMeter};
use latch_net::in_process::{self, peers, ClientSide};
use latch_net::territory::Territory;
use latch_net::transport::ClientEnd;
use latch_net::NodeId;
use latch_services::authority::Authority;
use latch_services::character::Locomotion;
use latch_services::intents::{Intent, Remote, Sources};
use latch_services::server::Server;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WALKERS: u64 = 6;
const TICKS: u64 = 90;

fn territory() -> Territory {
    let map = AuthorityMap::two_cells(NodeId(0), NodeId(1));
    Territory::new(map, 500_000)
}

/// Walkers on a floor that lies across the border, with a step up on the
/// far side. All walk east, then half of them back.
fn furnish(game: &mut Game, here: impl Fn(u64) -> bool) {
    let floor = LevelBox::metres([1., -0.25, 0.], [30., 0.5, 30.]).unwrap();
    let step = LevelBox::metres([1.5, 0.1, 0.], [1., 0.2, 30.]).unwrap();
    let settings = CharacterSettings::default();
    for (n, shape) in [(100, floor), (101, step)] {
        if here(n) {
            game.spawn_box(Key(n), shape).unwrap();
        }
    }
    for n in 0..WALKERS {
        if here(n) {
            let x = -0.4 * n as f64 - 0.3;
            let centre = Position::metres(x, settings.height / 2., 2. * n as f64).unwrap();
            game.spawn(Key(n), settings.at(centre).unwrap()).unwrap();
        }
    }
}

fn walk(game: &mut Game) {
    for tick in 0..TICKS {
        for n in 0..WALKERS {
            let back = tick >= 35 && n % 2 == 0;
            let goal = Locomotion::walking(if back { -127 } else { 127 }, 0);
            game.input_at(tick, Key(n), goal).unwrap();
        }
    }
}

type Log = Arc<Mutex<BTreeMap<u64, u64>>>;
type Half = (Authority, ClientSide, Log, TrafficMeter);

/// The two servers' authorities, their clients and hashes by tick.
fn split() -> [Half; 2] {
    let (a, b) = peers();
    let mut link = [Some(a), Some(b)];
    [0, 1].map(|me| {
        let mut game = Game::new();
        furnish(&mut game, |n| n % 2 == me);
        let links = [(NodeId(1 - me), link[me as usize].take().unwrap())];
        let exchange = BorderExchange::new(NodeId(me), territory(), links);
        let meter = exchange.traffic();
        game.join(exchange);
        if me == 1 {
            // Told to one server only, most of it about the other's walkers.
            walk(&mut game);
        }
        let (server_end, client) = in_process::pair_holding(1000);
        let mut authority = Authority::new(game, Sources::default(), Vec::new(), server_end);
        let log = Log::default();
        let writer = log.clone();
        authority.observe(move |tick, sim| {
            writer.lock().unwrap().insert(tick, sim.state_hash());
        });
        (authority, client, log, meter)
    })
}

#[test]
fn two_running_servers_give_the_game_of_one() {
    let mut alone = Game::new();
    furnish(&mut alone, |_| true);
    walk(&mut alone);

    let [(a, mut client_a, log_a, _), (b, mut client_b, log_b, east)] = split();
    let servers = [a, b].map(|authority| Server::start_for(authority, TICKS).unwrap());
    let ends = servers.map(|server| {
        while !server.is_finished() {
            std::thread::sleep(Duration::from_millis(5));
        }
        server.stop().unwrap()
    });
    let (log_a, log_b) = (log_a.lock().unwrap(), log_b.lock().unwrap());
    for tick in 0..TICKS {
        alone.step().unwrap();
        let sum = log_a[&tick].wrapping_add(log_b[&tick]);
        assert_eq!(sum, alone.simulation().state_hash(), "tick {tick}");
    }
    // They went to the other server and half of them came back.
    let on = |end: usize| {
        let sim = ends[end].authority.game.simulation();
        (0..WALKERS).filter(|&n| sim.contains(Key(n))).count()
    };
    assert_eq!((on(0), on(1)), (3, 3));
    // Besides what the first exchange sorted out.
    assert!(east.read().handed_in >= 6 && east.read().handed_out >= 3);
    // Each client is shown what its server owns.
    for (client, end) in [&mut client_a, &mut client_b].into_iter().zip(&ends) {
        let mut view = View::new();
        while let Ok(Some(packet)) = client.receive() {
            view.show(&packet.state).unwrap();
        }
        let game = &end.authority.game;
        assert_eq!(view.tick(), Some(TICKS));
        assert_eq!(view.state().state_hash(), game.simulation().state_hash());
        assert!(!end.neighbour_gone);
    }
}

#[test]
fn when_one_server_stops_the_other_ends_by_itself() {
    for first in [0, 1] {
        let [(a, _client_a, ..), (b, _client_b, ..)] = split();
        let mut servers = [a, b].map(|authority| Some(Server::start(authority).unwrap()));
        let other = servers[1 - first].take().unwrap();
        let first = servers[first].take().unwrap();
        while first.next_tick() < 5 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let asked = Instant::now();
        let stopped = first.stop().unwrap();
        while !other.is_finished() {
            assert!(asked.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(2));
        }
        let left = other.stop().unwrap();
        assert!(!stopped.neighbour_gone && left.neighbour_gone);
        // Both at the same whole tick, nothing lost on the way.
        let (one, two) = (&stopped.authority.game, &left.authority.game);
        assert_eq!(one.next_tick(), two.next_tick());
        let total = one.simulation().entity_count() + two.simulation().entity_count();
        assert_eq!(total as u64, WALKERS + 2);
    }
}

/// What a source asks of its actor.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Goal {
    x: i32,
}
latch_core::define_component!(Goal { x }, "two_servers.Goal");
impl Intent for Goal {}

/// Does what the goal of another entity says.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Follows {
    leader: Key,
}
latch_core::define_component!(Follows { leader }, "two_servers.Follows");

fn following() -> Schedule {
    let follow = System::new("follow")
        .reads::<Follows>()
        .writes::<Velocity>()
        .looks_up::<Goal>()
        .each(|c| {
            let (follows, velocity) = (c.read::<Follows>()?, c.write::<Velocity>()?);
            for i in 0..c.len() {
                let goal = c.lookup::<Goal>(follows[i].leader)?;
                velocity[i].x = goal.map_or(-1, |g| g.x);
            }
            Ok(())
        });
    Schedule::build(vec![follow, movement()]).unwrap()
}

const LEADER: Key = Key(1);
const FOLLOWER: Key = Key(2);

/// The hashes of all ticks as they settled, and the reruns of the game.
/// `me` is `None` for one server with both. The leader's packets reach only
/// the server that has it, `late` ticks after their tick.
fn follow(
    me: Option<u64>,
    link: Option<in_process::PeerSide>,
    goals: &[(i32, u64)],
) -> (BTreeMap<u64, u64>, u64) {
    let mut game = Game::from_simulation(Simulation::new(following(), 1));
    let at = |x| EntityBuilder::new().with(Position::metres(x, 0., 0.).unwrap());
    if me != Some(1) {
        game.spawn(LEADER, at(-1.).with(Goal::default())).unwrap();
    }
    if me != Some(0) {
        let follower = at(1.).with(Velocity::default());
        let follower = follower.with(Follows { leader: LEADER });
        game.spawn(FOLLOWER, follower).unwrap();
    }
    if let (Some(me), Some(link)) = (me, link) {
        let links = [(NodeId(1 - me), link)];
        game.join(BorderExchange::new(NodeId(me), territory(), links));
    }
    let remote = Remote::<Goal>::default();
    let mut sources = Sources::default();
    if me != Some(1) {
        sources.possess(LEADER, remote.clone());
    }
    let mut hashes = BTreeMap::new();
    for now in 0..goals.len() as u64 + ROLLBACK_TICKS + 1 {
        for (tick, &(x, late)) in goals.iter().enumerate() {
            if tick as u64 + late == now {
                remote.receive_goal(tick as u64, Goal { x });
            }
        }
        let note = |tick, sim: &Simulation| {
            hashes.insert(tick, sim.state_hash());
        };
        sources.step_observed(&mut game, note).unwrap();
    }
    (hashes, game.rollbacks().count)
}

/// Only the leader's server hears its source. The follower on the other
/// server must still read this tick's goal, and read it again when it was
/// late.
#[test]
fn what_a_source_asks_is_known_across_the_border() {
    for seed in [1u64, 2, 3] {
        let mut state = seed;
        let mut next = |bound: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) % bound
        };
        let late: Vec<_> = (0..60)
            .map(|_| (next(2_001) as i32 - 1_000, next(ROLLBACK_TICKS + 1)))
            .collect();
        let on_time: Vec<_> = late.iter().map(|&(x, _)| (x, 0)).collect();
        let (alone, _) = follow(None, None, &on_time);
        let (a, b) = peers();
        let (one, two) = std::thread::scope(|scope| {
            let one = scope.spawn(|| follow(Some(0), Some(a), &late));
            let two = scope.spawn(|| follow(Some(1), Some(b), &late));
            (one.join().unwrap(), two.join().unwrap())
        });
        for (tick, hash) in &alone {
            assert_eq!(one.0[tick].wrapping_add(two.0[tick]), *hash, "tick {tick}");
        }
        assert!(one.1 > 10);
        assert_eq!(one.1, two.1, "both went back together");
    }
}
