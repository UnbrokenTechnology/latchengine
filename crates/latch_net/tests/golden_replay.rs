//! Recorded games must give the recorded state after every tick, on every
//! CPU, operating system, thread count and number of servers, also when
//! inputs come late and the game rolls back.
//!
//! A change that is meant to change the simulation needs new recordings:
//! `LATCH_RECORD_GOLDEN=1 cargo test -p latch_net --test golden_replay`,
//! then the same test without the variable on another kind of CPU.

mod common;

use common::golden::{load, recorded, Golden, Recorded};
use common::grains::*;
use common::logic_game::{self as logic, Thrust};
use common::mixed_scene::{chain, mixed_pile, Ball, MixedScene};
use common::sand_scene::{lcg, params, Pos, Sand, Vel, DIAMETER};
use common::*;
use latch_core::character::{CharacterSettings, Locomotion};
use latch_core::collision::{DistanceLink, RegionResolver, ResolverConfig, SphereBody};
use latch_core::ecs::{Component, EntityBuilder};
use latch_core::scheduler::{Schedule, System, ROLLBACK_TICKS};
use latch_core::{character, feedback, level, Body, Key, LevelBox, Position, Velocity};
use latch_net::authority::AuthorityMap;
use latch_net::territory::Territory;
use latch_net::NodeId;

const TICKS: u64 = 1_000;

impl Recorded for Vel {
    fn to_numbers(self) -> [i32; 4] {
        [self.x, self.y, self.z, self.rest as i16].map(i32::from)
    }
    fn from_numbers(numbers: [i32; 4]) -> Self {
        let [x, y, z, rest] = numbers.map(|n| n as i16);
        let rest = rest as u16;
        Vel { x, y, z, rest, ..Vel::ZERO }
    }
}
impl Recorded for Thrust {
    fn to_numbers(self) -> [i32; 4] {
        [self.x, self.y, 0, 0]
    }
    fn from_numbers([x, y, _, _]: [i32; 4]) -> Self {
        Thrust { x, y }
    }
}
impl Recorded for Locomotion {
    fn to_numbers(self) -> [i32; 4] {
        let [x, z, jump] = self.encode().map(i32::from);
        [x, z, jump, 0]
    }
    fn from_numbers([x, z, jump, _]: [i32; 4]) -> Self {
        Locomotion::decode(&[x, z, jump].map(|n| n as u8)).unwrap()
    }
}

/// One server: on one thread, on all, and with the late inputs late.
fn check_alone<T: Component + Copy + Send + Sync>(golden: &Golden, case: &Case<T>) {
    let one_thread = rayon::ThreadPoolBuilder::new().num_threads(1);
    let one_thread = one_thread.build().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| golden.check("one thread", &[one_thread.install(|| case.alone())]));
        scope.spawn(|| golden.check("one server", &[case.alone()]));
        scope.spawn(|| {
            let late = case.alone_with_rollback();
            assert!(late.game.rollbacks().count > 100);
            assert_eq!(late.game.rollbacks().deepest, ROLLBACK_TICKS);
            golden.check("one server, rollback", &[late]);
        });
    });
}

fn check_split<T: Component + Copy + Send + Sync>(
    golden: &Golden,
    case: &Case<T>,
    servers: usize,
    territory: &Territory,
) {
    let split = case.split(servers, territory);
    for server in &split {
        assert!(server.game.rollbacks().count > 100);
        assert!(server.traffic.handed_in > 0);
    }
    golden.check(&format!("{servers} servers, rollback"), &split);
}

/// Four cells that meet at a corner.
fn corner() -> AuthorityMap {
    AuthorityMap::new(|cell| NodeId(u64::from(cell.x() >= 0) + 2 * u64::from(cell.z() >= 0)))
}

/// `per_tick` inputs a tick, no two for the same entity, 0 to 16 ticks late.
fn inputs<T>(
    seed: u64,
    keys: &[Key],
    per_tick: u64,
    servers: u64,
    mut value: impl FnMut(&mut dyn FnMut(u64) -> u64) -> T,
) -> Vec<Given<T>> {
    let mut next = lcg(seed);
    let share = keys.len() as u64 / per_tick;
    let mut out = Vec::new();
    for tick in 0..TICKS {
        for n in 0..per_tick {
            out.push(Given {
                tick,
                key: keys[(n * share + next(share)) as usize],
                value: value(&mut next),
                late: next(ROLLBACK_TICKS + 1),
                to: next(servers) as usize,
            });
        }
    }
    out
}

/// Characters and balls among boxes turned every way: the default game.
#[test]
fn characters_on_a_level() {
    const WALKERS: u64 = 16;
    let settings = CharacterSettings {
        return_below: Some(-5.),
        ..CharacterSettings::default()
    };
    let furnish = || {
        let mut next = lcg(14);
        let mut within = |low: f64, high: f64| low + (high - low) * next(10_001) as f64 / 10_000.;
        let mut scene = Vec::new();
        let mut add = |entity: EntityBuilder| scene.push((Key(scene.len() as u64), entity));
        for n in 0..WALKERS {
            let at = [n as f64 * 1.5 - 11.25, 4., within(-8., 8.)];
            let center = Position::meters(at[0], at[1], at[2]).unwrap();
            add(settings.at(center).unwrap());
        }
        for n in 0..24 {
            let at = [n as f64 - 11.75, within(4., 8.), within(-10., 10.)];
            let center = Position::meters(at[0], at[1], at[2]).unwrap();
            let body = Body::sphere(within(0.1, 0.5)).unwrap();
            let push = Velocity::new(within(-4e3, 4e3) as i32, 0, within(-4e3, 4e3) as i32);
            add(EntityBuilder::new().with(center).with(push).with(body));
        }
        let floor = LevelBox::meters([0., -0.5, 0.], [40., 1., 40.]).unwrap();
        add(EntityBuilder::new().with(floor));
        for n in 0..60 {
            let at = [within(-14., 14.), within(0., 0.4), within(-14., 14.)];
            let size = [within(1., 5.), within(0.1, 0.6), within(1., 5.)];
            // Curbs and steps, ramps, and boxes that lie anyhow.
            let turn = match n % 3 {
                0 => [0., within(-180., 180.), 0.],
                1 => [0., within(-180., 180.), within(-50., 50.)],
                _ => [0; 3].map(|_| within(-180., 180.)),
            };
            let shape = LevelBox::meters(at, size).unwrap().rotated(turn).unwrap();
            add(EntityBuilder::new().with(shape));
        }
        scene
    };
    let schedule = || {
        let systems = vec![
            feedback::pickups(),
            feedback::returns(),
            character::return_after_fall(),
            character::controller(),
            level::movement(),
        ];
        Schedule::build(systems).unwrap()
    };
    let walkers: Vec<Key> = (0..WALKERS).map(Key).collect();
    let mut case = Case {
        scene: &furnish,
        schedule: &schedule,
        inputs: inputs(36, &walkers, 2, 4, |next| {
            let mut axis = || next(255) as i32 - 127;
            let (x, z) = (axis(), axis());
            let jump = i32::from(next(3) == 0);
            Locomotion::from_numbers([x, z, jump, 0])
        }),
        ticks: TICKS,
    };
    let golden = load("characters", &mut case);
    check_alone(&golden, &case);
    check_split(&golden, &case, 2, &halves(500_000));
    check_split(&golden, &case, 4, &Territory::new(corner(), 500_000));
}

fn halves(margin: u32) -> Territory {
    Territory::new(AuthorityMap::two_cells(NodeId(0), NodeId(1)), margin)
}

/// Spawns, despawns and random numbers every tick.
#[test]
fn game_logic_with_random_numbers() {
    const WALKERS: usize = 200;
    let walkers: Vec<Key> = (0..WALKERS).map(logic::walker_key).collect();
    let mut case = Case {
        scene: &|| logic::scene(WALKERS, 0),
        schedule: &logic::schedule,
        inputs: inputs(20, &walkers, 3, 4, |next| Thrust {
            x: next(17) as i32 - 8,
            y: next(17) as i32 - 8,
        }),
        ticks: TICKS,
    };
    let golden = load("logic", &mut case);
    check_alone(&golden, &case);
    let placed = |territory: Territory| territory.placed_by::<logic::Pos>();
    check_split(&golden, &case, 2, &placed(halves(1_000)));
    check_split(&golden, &case, 4, &placed(Territory::new(corner(), 1_000)));
}

/// Equal grains shoved about with the order-free solver.
#[test]
fn grains_on_several_servers() {
    const COLS: i32 = 24;
    const ROWS: i32 = 6;
    let count = (COLS * ROWS * 2) as u64;
    let mut case = Case {
        scene: &|| block(COLS, ROWS, 2, 3),
        schedule: &|| schedule(floor()),
        inputs: shoves(3, (COLS as u64, count), TICKS, 4, ROLLBACK_TICKS),
        ticks: TICKS,
    };
    let golden = load("grains", &mut case);
    check_alone(&golden, &case);
    check_split(&golden, &case, 2, &two_cells(rule(floor())));
    let four = Territory::new(corner(), rule(floor())).placed_by::<Pos>();
    check_split(&golden, &case, 4, &four);
}

fn solve(config: ResolverConfig, half_width: i32) -> Schedule {
    let mut solver = RegionResolver::new(params(half_width), config);
    let collision = System::new("collision")
        .reads::<Key>()
        .writes::<Pos>()
        .writes::<Vel>()
        .looks_up::<SphereBody>()
        .looks_up::<DistanceLink>()
        .run_world(move |world, _| {
            solver.run::<Sand>(world)?;
            Ok(())
        });
    Schedule::build(vec![collision]).unwrap()
}

fn shove(next: &mut dyn FnMut(u64) -> u64) -> Vel {
    let [x, y, z] = [0; 3].map(|_| next(2_001) as i16 - 1_000);
    Vel { x, y, z, ..Vel::ZERO }
}

/// Every size and mass, a heavy ball on a chain and a net, thrown about.
/// Linked bodies cannot be split over servers yet.
#[test]
fn mixed_masses_and_links() {
    let build = || {
        let mut all = mixed_pile(150, [-14_000, 0, -14_000], [14_000, 14_000], 5);
        let mut add = |part: MixedScene, lift: [i32; 3]| {
            let first = all.balls.len() as u64;
            for ball in part.balls {
                let pos = [0, 1, 2].map(|axis| ball.pos[axis] + lift[axis]);
                let key = Key(first + ball.key.0);
                all.balls.push(Ball { key, pos, ..ball });
            }
            for (_, link) in part.links {
                let of = |key: Key| Key(first + key.0);
                all.link(of(link.a), of(link.b), link.length as i32);
            }
        };
        add(chain(12, 2_000, 100, [0.6, 0.8, 0.]), [0, 60_000, 0]);
        let mut net = MixedScene::default();
        for n in 0..25u64 {
            let (row, col) = ((n / 5) as i32, (n % 5) as i32);
            net.balls
                .push(Ball::new(n, [col * 2_000, 0, row * 2_000], 1_000, 1));
            if col > 0 {
                net.link(Key(n - 1), Key(n), 2_000);
            }
            if row > 0 {
                net.link(Key(n - 5), Key(n), 2_000);
            }
        }
        add(net, [-4_000, 90_000, -4_000]);
        all
    };
    let scene = || {
        let all = build();
        let balls = all.balls.iter().map(|ball| {
            let [x, y, z] = ball.vel;
            let vel = Vel { x, y, z, ..Vel::ZERO };
            (ball.key, grain(ball.pos, vel).with(ball.body))
        });
        let links = all.links.iter();
        let links = links.map(|&(key, link)| (key, EntityBuilder::new().with(link)));
        balls.chain(links).collect()
    };
    let config = ResolverConfig {
        order_free: true,
        ..ResolverConfig::default()
    };
    let balls = build().balls;
    let loose = balls
        .iter()
        .filter(|b| b.body.mass != SphereBody::IMMOVABLE);
    let keys: Vec<Key> = loose.map(|b| b.key).collect();
    let mut case = Case {
        scene: &scene,
        schedule: &|| solve(config, 15_000),
        inputs: inputs(63, &keys, 1, 1, shove),
        ticks: TICKS,
    };
    let golden = load("mixed", &mut case);
    check_alone(&golden, &case);
}

/// The default solver and its locked sleeping: one server by design.
#[test]
fn grains_with_the_default_solver() {
    for (name, lock_sleeping) in [("sand", false), ("sand_locked", true)] {
        let config = ResolverConfig {
            lock_sleeping,
            ..ResolverConfig::default()
        };
        let count = 12 * 12 * 6;
        let keys: Vec<Key> = (1..=count).map(Key).collect();
        let mut inputs = inputs(47, &keys, 1, 1, shove);
        // Pauses in which the pile falls asleep.
        inputs.retain(|i| i.tick % 300 < 100);
        let mut case = Case {
            scene: &|| block(12, 12, 6, 5),
            schedule: &|| solve(config, 8 * DIAMETER),
            inputs,
            ticks: TICKS,
        };
        let golden = load(name, &mut case);
        check_alone(&golden, &case);
    }
}

/// The comparison can fail: one input less is noticed in its tick.
#[test]
fn a_missing_input_is_noticed() {
    let mut case = Case::<Thrust> {
        scene: &|| logic::scene(200, 0),
        schedule: &logic::schedule,
        inputs: Vec::new(),
        ticks: TICKS,
    };
    let golden = recorded("logic", &mut case);
    let lost = case.inputs.remove(case.inputs.len() / 2);
    assert_eq!(golden.first_difference(&[case.alone()]), Some(lost.tick));
}
