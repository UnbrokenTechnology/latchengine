//! What servers refuse to run with, instead of giving a wrong result.

mod common;

use common::grains::*;
use latch_core::ecs::EntityBuilder;
use latch_core::feedback::Score;
use latch_core::scheduler::{SimError, Simulation};
use latch_core::{Game, Key, LevelBox, Position};
use latch_net::authority::AuthorityMap;
use latch_net::cell::{CellGrid, CELL_METRES};
use latch_net::exchange::BorderExchange;
use latch_net::in_process::peers;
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

#[test]
fn a_neighbour_that_ends_or_says_nothing_ends_the_wait() {
    let (mine, theirs) = peers();
    let mut alone = game(1);
    let exchange = BorderExchange::new(NodeId(0), two_cells(10), [(NodeId(1), mine)]);
    alone.join(exchange.with_patience(PATIENCE));
    assert!(text(&alone.step()).contains("no word from NodeId(1)"));
    drop(theirs);
    assert!(matches!(alone.step(), Err(SimError::NeighbourGone)));
    // Its state is that of the last whole tick, and it can go on by itself.
    assert_eq!(alone.next_tick(), 0);
    alone.leave().unwrap();
    alone.step().unwrap();
}

#[test]
fn a_game_with_neighbours_is_stepped_not_advanced() {
    let (mine, _theirs) = peers();
    let mut game = game(1);
    game.join(BorderExchange::new(
        NodeId(0),
        two_cells(10),
        [(NodeId(1), mine)],
    ));
    let result = game.advance(Duration::from_millis(16));
    assert!(matches!(result, Err(SimError::AdvanceWithNeighbours)));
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
    let side = CELL_METRES * 100_000;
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
    let floor = LevelBox::metres([10., 0., -5.], [40., 1., 20.]).unwrap();
    let place = floor.place();
    let at = Position::metres(10., 0., -5.).unwrap();
    assert_eq!((place.x, place.z), (at.x, at.z));
    let near = |got: i32, metres: i32| (got - metres * 100_000).unsigned_abs() <= 1;
    assert!(near(place.reach[0], 20) && near(place.reach[1], 10));
    // Turned by 90 degrees its long side lies along z.
    let turned = floor.rotated([0., 90., 0.]).unwrap().place();
    assert!(turned.reach[1] >= 20 * 100_000);
}
