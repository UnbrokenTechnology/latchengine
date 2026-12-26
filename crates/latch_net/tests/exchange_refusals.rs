//! What servers refuse to run with, instead of giving a wrong result.

mod common;

use common::grains::*;
use latch_core::ecs::EntityBuilder;
use latch_core::feedback::Score;
use latch_core::collision::SphereBody;
use latch_core::ecs::query::{Bvh, Ray, SpatialGrid, StandardLimits, WorldLimits};
use latch_core::scheduler::{Schedule, SimError, Simulation, System};
use latch_core::{Game, Key, LevelBox, Position, Velocity};
use latch_net::authority::AuthorityMap;
use latch_net::cell::{CellGrid, CELL_METERS};
use latch_net::exchange::BorderExchange;
use latch_net::in_process::{peers, PeerSide};
use latch_net::placed::Placed;
use latch_net::territory::Territory;
use latch_net::{CellId, NodeId};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_millis(200);

fn game(seed: u64) -> Game {
    Game::from_simulation(Simulation::new(schedule(space()), seed))
}

/// Two servers; their first `steps` steps, up to the first error of each.
fn both(
    games: [Game; 2],
    territories: [Territory; 2],
    steps: usize,
) -> [(Game, Result<(), SimError>); 2] {
    let (a, b) = peers();
    let [game_a, game_b] = games;
    let [land_a, land_b] = territories;
    let run = |mut game: Game, me: u64, land, link| {
        let exchange = BorderExchange::new(NodeId(me), land, [(NodeId(1 - me), link)]);
        game.join(exchange.with_patience(PATIENCE));
        let result = (0..steps).try_for_each(|_| game.step());
        (game, result)
    };
    std::thread::scope(|scope| {
        let a = scope.spawn(|| run(game_a, 0, land_a, a));
        let b = scope.spawn(|| run(game_b, 1, land_b, b));
        [a.join().unwrap(), b.join().unwrap()]
    })
}

fn text(result: &Result<(), SimError>) -> String {
    result.as_ref().expect_err("refused").to_string()
}

#[test]
fn an_entity_that_is_nowhere_is_refused() {
    let mut lost = game(1);
    let nowhere = EntityBuilder::new().with(Score::default());
    lost.spawn(Key(77), nowhere).unwrap();
    let [(_, a), (_, b)] = both([lost, game(1)], [two_cells(10), two_cells(10)], 3);
    assert!(text(&a).contains("Key(77)"), "{}", text(&a));
    // The other one is told, or notices the silence.
    assert!(b.is_err());
}

#[test]
fn servers_that_are_not_one_world_are_refused() {
    let lands = || [two_cells(10), two_cells(10)];
    let [(_, a), (_, b)] = both([game(1), game(2)], lands(), 3);
    assert!(matches!(a, Err(SimError::OutOfStep { .. })), "seeds");
    assert!(matches!(b, Err(SimError::OutOfStep { .. })));

    let mut ahead = game(1);
    ahead.step().unwrap();
    let [(_, a), _] = both([ahead, game(1)], lands(), 3);
    assert!(matches!(a, Err(SimError::OutOfStep { .. })), "ticks");

    let [(_, a), _] = both([game(1), game(1)], [two_cells(10), two_cells(11)], 3);
    assert!(text(&a).contains("splits the world differently"));

    let stranger =
        Territory::new(AuthorityMap::new(|_| NodeId(9)), 10).placed_by::<common::sand_scene::Pos>();
    let mut one = game(1);
    one.spawn(Key(1), grain([0; 3], moving(0))).unwrap();
    let [(_, a), _] = both([one, game(1)], [stranger.clone(), stranger], 3);
    assert!(text(&a).contains("not one of the servers"), "{}", text(&a));
}

latch_core::define_world_limits!(Yard { look: 0.01 METERS, widest_body: 0.002 METERS });
latch_core::define_range!(Glance, 0.01 METERS in Yard);

/// One server, whose copies reach `margin` far, and a body that asks its
/// views what is near and what a ray hits. `stated`: the game says `Yard`.
fn look(margin: u32, stated: bool) -> Result<(), SimError> {
    let ask = System::new("ask")
        .reads::<Position>()
        .writes::<Velocity>()
        .queries::<Position, SpatialGrid>()
        .queries::<Position, Bvh>()
        .each(move |chunk| {
            for &at in chunk.read::<Position>()? {
                let grid = chunk.query::<Position, SpatialGrid>()?;
                grid.for_each_near(at, Glance::full(), |_| {});
                let bvh = chunk.query::<Position, Bvh>()?;
                let far = Position { x: 90_000, ..at };
                bvh.first_hit(&Ray::within::<Glance>(at, far));
            }
            Ok(())
        });
    let mut schedule = Schedule::build(vec![ask]).unwrap();
    if stated {
        schedule = schedule.with_limits::<Yard>();
    }
    let mut game = Game::from_simulation(Simulation::new(schedule, 0));
    let body = EntityBuilder::new()
        .with(Position::default())
        .with(Velocity::default())
        .with(SphereBody { diameter: 200, mass: 1 });
    game.spawn(Key(1), body).unwrap();
    let land = Territory::new(AuthorityMap::new(|_| NodeId(0)), margin);
    let nobody: [(NodeId, PeerSide); 0] = [];
    game.join(BorderExchange::new(NodeId(0), land, nobody));
    let result = game.step();
    assert_eq!(game.next_tick(), u64::from(result.is_ok()));
    result
}

#[test]
fn a_server_with_too_few_copies_for_its_systems_does_not_start() {
    // 1,000 to look and 100 for half of the widest body.
    assert_eq!(Yard::MARGIN, 1_100);
    look(1_100, true).unwrap();
    let refused = text(&look(1_099, true));
    assert!(
        refused.contains("margin is 1099 units, but the systems of this game need 1100"),
        "{refused}"
    );
    // A game that states nothing needs what the engine assumes.
    look(StandardLimits::MARGIN, false).unwrap();
    assert!(text(&look(StandardLimits::MARGIN - 1, false)).contains("need 6500000"));
}

#[test]
fn a_neighbor_that_ends_or_says_nothing_ends_the_wait() {
    let (mine, theirs) = peers();
    let mut alone = game(1);
    let exchange = BorderExchange::new(NodeId(0), two_cells(10), [(NodeId(1), mine)]);
    alone.join(exchange.with_patience(PATIENCE));
    assert!(text(&alone.step()).contains("no word from NodeId(1)"));
    drop(theirs);
    assert!(matches!(alone.step(), Err(SimError::NeighborGone)));
    // Its state is that of the last whole tick, and it can go on by itself.
    assert_eq!(alone.next_tick(), 0);
    alone.leave().unwrap();
    alone.step().unwrap();
}

#[test]
fn a_game_with_neighbors_is_stepped_not_advanced() {
    let (mine, _theirs) = peers();
    let mut game = game(1);
    game.join(BorderExchange::new(
        NodeId(0),
        two_cells(10),
        [(NodeId(1), mine)],
    ));
    let result = game.advance(Duration::from_millis(16));
    assert!(matches!(result, Err(SimError::AdvanceWithNeighbors)));
}

/// Older than the window is refused on both sides alike; 16 late counts.
#[test]
fn too_late_is_too_late_on_every_server() {
    for (late, counts) in [(16, true), (17, false)] {
        let (a, b) = peers();
        let run = |me: u64, link| {
            let mut game = game(1);
            if me == 0 {
                game.spawn(Key(1), grain([-9_000, 0, 0], moving(0)))
                    .unwrap();
            }
            let land = two_cells(100_000);
            game.join(BorderExchange::new(
                NodeId(me),
                land,
                [(NodeId(1 - me), link)],
            ));
            for now in 0..40 {
                if me == 1 && now == 5 + late {
                    let taken = game.input_at(5, Key(1), moving(300)).is_ok();
                    assert_eq!(taken, counts);
                    assert_eq!(game.rollbacks().refused, u64::from(!counts));
                }
                game.step().unwrap();
            }
            (game.rollbacks().count, game.simulation().state_hash())
        };
        let (a, b) = std::thread::scope(|scope| {
            let (a, b) = (scope.spawn(|| run(0, a)), scope.spawn(|| run(1, b)));
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!((a.0, b.0), (u64::from(counts), u64::from(counts)));
        // 35 steps of 300 from -9,000 end across the border.
        assert_eq!(b.1 != 0, counts, "server 1 owns it in the end");
    }
}

#[test]
fn cells_are_squares_of_whole_units() {
    let grid = CellGrid::default();
    let side = CELL_METERS * 100_000;
    assert_eq!(grid.side(), side);
    for (x, cell) in [
        (0, 0),
        (side - 1, 0),
        (side, 1),
        (-1, -1),
        (-side, -1),
        (-side - 1, -2),
        (i32::MIN, -112),
        (i32::MAX, 111),
    ] {
        assert_eq!(grid.cell_of(x, 0).x(), cell, "x {x}");
        assert_eq!(grid.cell_of(0, x).z(), cell, "z {x}");
        let id = CellId::at(cell, -cell);
        assert_eq!((id.x(), id.z()), (cell, -cell));
    }
}

#[test]
fn a_floor_reaches_as_far_as_its_edges() {
    let floor = LevelBox::meters([10., 0., -5.], [40., 1., 20.]).unwrap();
    let place = floor.place();
    let at = Position::meters(10., 0., -5.).unwrap();
    assert_eq!((place.x, place.z), (at.x, at.z));
    let near = |got: i32, meters: i32| (got - meters * 100_000).unsigned_abs() <= 1;
    assert!(near(place.reach[0], 20) && near(place.reach[1], 10));
    // Turned by 90 degrees its long side lies along z.
    let turned = floor.rotated([0., 90., 0.]).unwrap().place();
    assert!(turned.reach[1] >= 20 * 100_000);
}

/// Two servers; `act(server, tick, game)` runs before each step.
fn in_step(
    act: impl Fn(u64, u64, &mut Game) + Sync,
    sample: impl Fn(u64, &Simulation, &mut latch_core::scheduler::TickInputs) + Sync,
) -> Result<u64, SimError> {
    let (a, b) = peers();
    let run = |me: u64, link| {
        let mut game = game(1);
        if me == 0 {
            // Server 0's body can reach the one on the border without crossing.
            game.spawn(Key(1), grain([-9_000, 0, 0], moving(0)))
                .unwrap();
            game.spawn(Key(2), grain([0, 0, 0], moving(0))).unwrap();
        }
        let link = [(NodeId(1 - me), link)];
        let exchange = BorderExchange::new(NodeId(me), two_cells(1_000_000), link);
        game.join(exchange.with_patience(PATIENCE));
        for now in 0..60 {
            act(me, now, &mut game);
            game.step_with(|sim, inputs| sample(me, sim, inputs))?;
        }
        Ok::<u64, SimError>(game.simulation().state_hash())
    };
    std::thread::scope(|scope| {
        let (a, b) = (scope.spawn(|| run(0, a)), scope.spawn(|| run(1, b)));
        let (a, b) = (a.join().unwrap(), b.join().unwrap());
        Ok(u64::wrapping_add(a?, b?))
    })
}

#[test]
fn an_input_late_after_the_servers_agreed_waits_for_the_next_tick() {
    let give = |between: bool| {
        in_step(
            move |me, now, game| {
                if between {
                    game.agree().unwrap();
                }
                if me == 1 && now == 20 {
                    game.input_at(12, Key(1), moving(300)).unwrap();
                }
            },
            |_, _, _| {},
        )
    };
    assert_eq!(give(true).unwrap(), give(false).unwrap());
}

/// The servers sample for the bodies they own. One that also samples for a
/// body of the other server must not see it differently than its owner does.
#[test]
fn a_sample_for_an_entity_of_another_server_does_not_count() {
    let run = |foreign: bool| {
        in_step(
            |_, _, _| {},
            move |me, sim, inputs| {
                if me == 0 && sim.tick_number() == 0 {
                    inputs.set(Key(1), moving(300));
                }
                if foreign && me == 1 && !sim.contains(Key(1)) {
                    inputs.set(Key(1), moving(-300));
                }
            },
        )
        .unwrap()
    };
    let touched = in_step(|_, _, _| {}, |_, _, _| {}).unwrap();
    assert_ne!(run(false), touched, "the body moves");
    assert_eq!(run(true), run(false));
}

/// Of two values for the same component and tick, the owner's counts.
#[test]
fn an_owner_overrules_what_another_server_gives() {
    for (key, owner) in [(Key(1), 0), (Key(2), 1)] {
        for late in [0, 6] {
            let run = |both: bool| {
                in_step(
                    move |me, now, game| {
                        if now == 5 + late && (both || me == owner) {
                            let value = moving(if me == 0 { 100 } else { 200 });
                            game.input_at(5, key, value).unwrap();
                        }
                    },
                    |_, _, _| {},
                )
                .unwrap()
            };
            assert_eq!(run(true), run(false), "{key:?}, {late} late");
        }
    }
}

/// If neither owns the entity, the larger number counts.
#[test]
fn of_two_servers_that_do_not_own_an_entity_the_larger_number_counts() {
    let nodes = [NodeId(0), NodeId(1), NodeId(2)];
    let run = |both: bool| {
        std::thread::scope(|scope| {
            let ends = latch_net::in_process::mesh(&nodes).into_iter().enumerate();
            let servers: Vec<_> = ends
                .map(|(me, links)| {
                    scope.spawn(move || {
                        let mut game = game(1);
                        if me == 0 {
                            let body = grain([-90_000, 0, 0], moving(0));
                            game.spawn(Key(1), body).unwrap();
                        }
                        let node = NodeId(me as u64);
                        game.join(BorderExchange::new(node, two_cells(10), links));
                        for now in 0..20 {
                            if now == 5 && (me == 2 || both && me == 1) {
                                game.input(Key(1), moving(100 * me as i16));
                            }
                            game.step().unwrap();
                        }
                        game.simulation().state_hash()
                    })
                })
                .collect();
            let hashes = servers.into_iter().map(|s| s.join().unwrap());
            hashes.fold(0, u64::wrapping_add)
        })
    };
    assert_eq!(run(true), run(false));
}
