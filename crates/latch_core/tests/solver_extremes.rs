//! The solvers at the ends of their ranges: the world's edges, the highest
//! speeds, the biggest spheres, the greatest masses and tall stacks. Tests
//! are built with overflow checks, so a sum or product that does not fit
//! fails here.

mod common;

use common::mixed_scene::*;
use common::sand_scene::{box_walls, lcg, move_all, params, states_by_entity, Pos, Sand, Vel, DIAMETER};
use latch_core::collision::{BoxWalls, RegionResolver, ResolverConfig, ResolverError, SleepParams, SphereBody, SphereParams};
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::{spawn, Fraction};

const PASSES: usize = 10;
const EDGE: i32 = i32::MAX;

fn open_space() -> SphereParams {
    SphereParams { walls: BoxWalls::OPEN, gravity: [0; 3], sleep: SleepParams::OFF, ..params(0) }
}

fn moved(p: [i32; 3], by: [i32; 3]) -> [i32; 3] {
    [0, 1, 2].map(|a| p[a] + by[a])
}

fn walls_moved(walls: BoxWalls, by: [i32; 3]) -> BoxWalls {
    BoxWalls { min: moved(walls.min, by), max: moved(walls.max, by) }
}

/// Where the corner of a 1 m box touches the end of the world, on every axis
/// at the upper end and on every axis at the lower one.
const CORNERS: [[i32; 3]; 2] = [[EDGE - 50_000; 3], [-EDGE + 50_000; 3]];

/// A mixed pile falls in a corner of the world as it does at its centre, to
/// the last unit: nothing in it knows how far out it is.
#[test]
fn mixed_piles_are_alike_everywhere_in_the_world() {
    let pile = mixed_pile(300, [-9_000, 0, -9_000], [9_000, 9_000], 7);
    let walls = BoxWalls { min: [-8_000, 1_000, -8_000], max: [8_000, 49_000, 8_000] };
    let inside = SphereParams { walls, ..params(9_000) };
    let mut middle = MixedRun::new(pile.clone(), inside, order_free(PASSES));
    let mut corners = CORNERS.map(|by| {
        let mut scene = pile.clone();
        scene.balls.iter_mut().for_each(|b| b.pos = moved(b.pos, by));
        MixedRun::new(scene, SphereParams { walls: walls_moved(walls, by), ..inside }, order_free(PASSES))
    });
    for tick in 0..250 {
        middle.tick();
        let expected = middle.states();
        for (run, by) in corners.iter_mut().zip(CORNERS) {
            run.tick();
            for (key, (p, v)) in run.states() {
                let (q, w) = expected[&key];
                assert_eq!([p.x, p.y, p.z], moved([q.x, q.y, q.z], by), "tick {tick}, {key:?}");
                assert_eq!((v.x, v.y, v.z, v.rest), (w.x, w.y, w.z, w.rest), "tick {tick}, {key:?}");
            }
        }
    }
}

/// Grains of the default solver settle in a corner of the world too, inside
/// the walls and as little pressed in as elsewhere.
#[test]
fn sand_settles_at_the_edge_of_the_world() {
    for config in [ResolverConfig::default(), ResolverConfig { lock_sleeping: true, ..ResolverConfig::default() }] {
        for by in [[0; 3], CORNERS[0], CORNERS[1]] {
            let walls = walls_moved(BoxWalls { min: [-8_000, 1_000, -8_000], max: [8_000, 50_000, 8_000] }, by);
            let mut world = World::new();
            for i in 0..512 {
                let at = moved([-7_000 + i % 8 * 2_000, 1_500 + i / 64 * 2_100, -7_000 + i / 8 % 8 * 2_000], by);
                spawn!(world, Key(i as u64), Pos::at(moved(at, [i % 7, 0, i % 5])), Vel::ZERO);
            }
            let mut resolver = RegionResolver::new(SphereParams { walls, ..params(9_000) }, config);
            for _ in 0..600 {
                resolver.run::<Sand>(&mut world).unwrap();
                world.swap_buffers();
            }
            let states = states_by_entity(&world);
            assert_eq!(states.len(), 512);
            for (i, (_, p, v)) in states.iter().enumerate() {
                let at = [p.x, p.y, p.z];
                assert!((0..3).all(|a| (walls.min[a]..=walls.max[a]).contains(&at[a])), "{by:?}: {at:?}");
                assert_eq!((v.x, v.y, v.z), (0, 0, 0), "{by:?}: still moving");
                for (_, q, _) in &states[..i] {
                    assert!(distance(*p, *q) > 0.95 * f64::from(DIAMETER), "{by:?}: {p:?} in {q:?}");
                }
            }
        }
    }
}

/// Everything at the greatest speed there is, in all directions, in a small
/// closed box: both solvers keep every grain inside and out of the others.
#[test]
fn the_highest_speeds_stay_in_range() {
    let walls = BoxWalls { min: [-9_000; 3], max: [9_000; 3] };
    let mut next = lcg(11);
    for config in [ResolverConfig::default(), order_free(PASSES)] {
        for sizes in [false, true] {
            if sizes && !config.order_free {
                continue;
            }
            let params = SphereParams { walls, linear_damping: Fraction::ALL, sleep: SleepParams::OFF, ..params(10_000) };
            let mut world = World::new();
            for i in 0..216i32 {
                let at = [i % 6, i / 6 % 6, i / 36].map(|c| -7_500 + 3_000 * c);
                let mut speed = || if next(2) == 0 { i16::MIN } else { i16::MAX };
                let vel = Vel { x: speed(), y: speed(), z: speed(), ..Vel::ZERO };
                if sizes {
                    let body = SphereBody { diameter: 1_000 + i % 3 * 900, mass: [1, 1_000, u32::MAX - 1][i as usize % 3] };
                    spawn!(world, Key(i as u64), Pos::at(at), vel, body);
                } else {
                    spawn!(world, Key(i as u64), Pos::at(at), vel);
                }
            }
            let mut resolver = RegionResolver::new(params, config);
            for tick in 0..200 {
                resolver.run::<Sand>(&mut world).unwrap();
                world.swap_buffers();
                for (id, p, _) in states_by_entity(&world) {
                    assert!([p.x, p.y, p.z].iter().all(|c| c.abs() <= 9_500), "tick {tick}: {id} at {p:?}");
                }
                // Hold the speed at its limit for a while.
                if tick < 100 {
                    let fast = |v: i16| if v < 0 { i16::MIN } else { i16::MAX };
                    move_all(&mut world, |p, v| (p, Vel { x: fast(v.x), y: fast(v.y), z: fast(v.z), ..v }));
                }
            }
        }
    }
}

/// Two spheres meet head-on, each as fast as can be on all three axes.
#[test]
fn the_fastest_pair_does_not_pass_through() {
    for (diameter, mass) in [(200, 1), (2_000, 1), (2_000, u32::MAX - 1), (400_000, 1_000)] {
        let far = diameter.max(30_000);
        let balls = vec![
            Ball::new(1, [-far; 3], diameter, mass).moving([i16::MAX; 3]),
            Ball::new(2, [far; 3], diameter, mass).moving([-i16::MAX; 3]),
        ];
        let mut run = MixedRun::new(MixedScene::of(balls), open_space(), order_free(PASSES));
        run.ticks(200);
        let (a, b) = (run.state(1), run.state(2));
        assert!(a.0.x < b.0.x && a.0.y < b.0.y && a.0.z < b.0.z, "{diameter}: {a:?} {b:?}");
        assert!(run.overlap().0 < 1.0, "{diameter}: {:?}", run.overlap());
        assert_eq!((a.1.x, b.1.x), (0, 0), "{diameter}: equal and opposite, so both stop");
    }
}

/// The biggest spheres there may be, one on the other, with a grain of sand
/// on top. One bigger is refused.
#[test]
fn the_biggest_spheres_rest_on_each_other() {
    let margin = 500;
    let big = SphereParams::LARGEST - margin;
    let walls = BoxWalls { min: [-EDGE, 1_000, -EDGE], max: [EDGE; 3] };
    let params = SphereParams { walls, contact_margin: margin, ..params(9_000) };
    let scene = |diameter: i32| {
        MixedScene::of(vec![
            Ball::new(1, [0, diameter / 2, 0], diameter, u32::MAX - 1),
            Ball::new(2, [0, diameter / 2 + diameter, 0], diameter, 1_000_000),
            Ball::new(3, [0, 2 * diameter + 1_000, 0], 2_000, 1),
        ])
    };
    let mut run = MixedRun::new(scene(big), params, order_free(PASSES));
    run.ticks(300);
    let height = |k| run.state(k).0.y;
    assert!((height(1) - big / 2).abs() <= 2, "{}", height(1));
    assert!((height(2) - big / 2 - big).abs() <= 50, "{}", height(2) - big / 2 - big);
    assert!((height(3) - 2 * big - 1_000).abs() <= 100, "{}", height(3) - 2 * big - 1_000);

    let mut world = scene(big + 1).world(1);
    let refused = RegionResolver::new(params, order_free(PASSES)).run::<Sand>(&mut world);
    assert!(matches!(refused, Err(ResolverError::BadBody { .. })));
    let mut resolver = RegionResolver::new(SphereParams { diameter: big + 1, ..params }, ResolverConfig::default());
    assert!(matches!(resolver.run::<Sand>(&mut World::new()), Err(ResolverError::BadDiameter(_))));
}

/// The greatest mass there is meets the least: the heavy one goes on as if
/// nothing were there, and the light one goes with it.
#[test]
fn the_greatest_mass_ratio_pushes_without_noticing() {
    for light in [1, 7] {
        for speed in [1, 300, i16::MAX] {
            let balls = vec![
                Ball::new(1, [-200_000, 0, 0], 8_000, u32::MAX - 1).moving([speed, 0, 0]),
                Ball::new(2, [-194_990, 0, 0], 2_000, light),
                Ball::new(3, [-192_980, 0, 0], 2_000, light),
            ];
            let params = SphereParams { linear_damping: Fraction::ALL, ..open_space() };
            let mut run = MixedRun::new(MixedScene::of(balls), params, order_free(PASSES));
            run.ticks(100);
            // Stored speeds are whole: one unit goes to rounding.
            let left = run.state(1).1.x;
            assert!((speed - 1..=speed).contains(&left), "mass {light}, speed {speed}: {left}");
            for k in [2, 3] {
                let v = run.state(k).1.x;
                assert!((v - speed).abs() <= 1, "mass {light}, speed {speed}: sphere {k} at {v}");
            }
            assert!(run.overlap().0 < 1.0, "mass {light}, speed {speed}: {:?}", run.overlap());
        }
    }
}

/// A column of 200 spheres, one wide, under four times the usual gravity.
/// Ten passes a tick are far too few to carry that load, so it is pressed
/// together (by a third at worst, as with the float solver before), but it
/// stays in order and nothing slips through.
#[test]
fn a_tall_column_stands() {
    const HIGH: i32 = 200;
    for heavier_upwards in [false, true] {
        let mut world = World::new();
        for i in 0..HIGH {
            let mass = if heavier_upwards { 1 + 5 * i as u32 } else { 1 };
            spawn!(world, Key(i as u64), Pos { x: 0, y: DIAMETER / 2 + i * DIAMETER, z: 0 }, Vel::ZERO, SphereBody { diameter: DIAMETER, mass });
        }
        let params = SphereParams { walls: box_walls(DIAMETER, DIAMETER / 2), gravity: [0, -200, 0], ..params(DIAMETER / 2) };
        let mut resolver = RegionResolver::new(params, order_free(PASSES));
        let mut lowest = i32::MAX;
        for _ in 0..1_500 {
            resolver.run::<Sand>(&mut world).unwrap();
            world.swap_buffers();
            let states = states_by_key(&world);
            let gaps = (1..HIGH as u64).map(|k| states[&Key(k)].0.y - states[&Key(k - 1)].0.y);
            lowest = lowest.min(gaps.min().unwrap());
        }
        let states = states_by_key(&world);
        let gaps: Vec<i32> = (1..HIGH as u64).map(|k| states[&Key(k)].0.y - states[&Key(k - 1)].0.y).collect();
        let (worst, moving) = (gaps.iter().min().unwrap(), states.values().filter(|(_, v)| v.y != 0).count());
        println!("column, heavier upwards {heavier_upwards}: closest {lowest}, at the end {worst} of {DIAMETER}, {moving} moving");
        assert!(lowest > DIAMETER / 2 && *worst > DIAMETER * 6 / 10, "closest {lowest}, at the end {worst}");
    }
}

/// A chain of 40 links of 25 m each, a kilometre long, with the greatest
/// mass at its end, swings without stretching.
#[test]
fn a_kilometre_of_chain_holds_the_greatest_mass() {
    for ball in [1, u32::MAX - 1] {
        let mut scene = chain(40, 2_500_000, ball, [1.0, 0.0, 0.0]);
        for b in &mut scene.balls {
            b.body.diameter = 2_000;
        }
        let params = SphereParams { gravity: [0, -50, 0], linear_damping: Fraction::ALL, ..open_space() };
        let mut run = MixedRun::new(scene, params, order_free(PASSES));
        let mut worst: f64 = 0.0;
        for _ in 0..600 {
            run.tick();
            worst = run.link_lengths().into_iter().fold(worst, |w, l| w.max((l - 1.0).abs()));
        }
        assert!(worst < 0.01, "ball {ball}: stretched by {:.2}%", 100.0 * worst);
        assert!(run.state(40).0.y < -1_000_000, "ball {ball} hangs in the air: {:?}", run.state(40));
    }
}
