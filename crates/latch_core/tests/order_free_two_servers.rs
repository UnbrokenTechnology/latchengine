//! Equal masses. Two servers each solve the contacts they care about, from their own
//! bodies and copies of the other's, send no results to each other, and end
//! every tick with the same bits as one server holding everything, if and
//! only if the copies go as deep as the solver makes passes.

mod common;

use common::car_queue::*;
use common::keyed_pile::jittered_grains;
use common::sand_scene::{params, Vel, DIAMETER};
use common::server_pair::*;
use latch_core::collision::{RegionResolver, ResolverConfig, SphereParams};
use latch_core::scheduler::TickInputs;

const PASSES: usize = 10;

fn order_free() -> ResolverConfig {
    ResolverConfig { order_free: true, iterations: PASSES, ..ResolverConfig::default() }
}

/// First tick at which two servers with `depth` copied cars differ from one
/// server, and how many cars changed server.
fn cars_differ_at(depth: usize, ticks: u64, between: impl FnMut(u64, &mut ServerPair)) -> (Option<u64>, usize) {
    let mut single = one_server(&cars(), car_params(), order_free());
    let mut pair = ServerPair::new(&cars(), car_params(), order_free(), MIDDLE, Copies::Nearest(depth));
    (first_difference(&mut pair, &mut single, ticks, driver_inputs, between), pair.handed_over)
}

#[test]
fn forty_cars_agree_when_copied_as_deep_as_the_passes() {
    let (differ, handed_over) = cars_differ_at(PASSES, 5_000, |_, _| {});
    assert_eq!(differ, None);
    assert!(handed_over > 0, "no car crossed the border");
}

#[test]
fn forty_cars_disagree_with_one_car_less() {
    let mut first = Vec::new();
    for depth in 0..PASSES {
        let (differ, _) = cars_differ_at(depth, 1_000, |_, _| {});
        println!("{depth:2} cars copied: differ from tick {differ:?}");
        first.push(differ.unwrap_or_else(|| panic!("{depth} copies should not be enough")));
    }
    assert!(first.is_sorted(), "deeper copies should not fail sooner: {first:?}");
}

#[test]
fn the_border_may_move_at_any_time() {
    let border = |after_car: i32| MIDDLE + (after_car - 20) * CAR;
    let (differ, handed_over) = cars_differ_at(PASSES, 1_500, |t, pair| {
        if t % 100 == 60 {
            pair.border = border([13, 30, 5, 20][t as usize / 100 % 4]);
            pair.exchange();
        }
    });
    assert_eq!(differ, None);
    assert!(handed_over > 100, "only {handed_over} hand-overs");
}

/// A pile 90 grains wide, split in the middle.
fn wide_pile() -> (Scene, SphereParams) {
    let grains = jittered_grains(90, 4, 8, 300);
    let mut params = params(92 * DIAMETER / 2);
    (params.walls.min[2], params.walls.max[2]) = (-2 * DIAMETER, 2 * DIAMETER);
    (grains.into_iter().map(|(key, pos)| (key, pos, Vel::ZERO)).collect(), params)
}

fn pile_differs_at(distance: u64, ticks: u64) -> (Option<u64>, usize) {
    let (scene, params) = wide_pile();
    let mut single = one_server(&scene, params, order_free());
    let mut pair = ServerPair::new(&scene, params, order_free(), 0, Copies::Within(distance));
    let differ = first_difference(&mut pair, &mut single, ticks, |_| TickInputs::new(), |t, pair| {
        let fastest = pair.states().values().map(|(_, v)| v.x.unsigned_abs().max(v.y.unsigned_abs()).max(v.z.unsigned_abs())).max();
        assert!(fastest.unwrap() < PILE_AXIS_SPEED, "tick {t}: faster than the copy distance allows");
    });
    let asleep = states(&single).values().filter(|(_, v)| v.rest >= params.sleep.ticks).count();
    (differ, asleep)
}

/// No grain of the pile moves faster than this along any axis.
const PILE_AXIS_SPEED: u16 = 1_000;

#[test]
fn a_settling_and_sleeping_pile_agrees() {
    let resolver = RegionResolver::new(wide_pile().1, order_free());
    // Length of the fastest step, with one tick of gravity on top.
    let distance = resolver.copy_distance_for_equal_masses(DIAMETER as u32, (f64::from(PILE_AXIS_SPEED + 50) * 3f64.sqrt()) as u32 + 1);
    assert!(distance < 45 * DIAMETER as u64, "the copies would cover the whole pile");
    let (differ, asleep) = pile_differs_at(distance, 600);
    assert_eq!(differ, None);
    assert!(asleep > 1_000, "only {asleep} grains fell asleep: sleep was not tested");
    let (differ, _) = pile_differs_at(2 * DIAMETER as u64, 600);
    assert!(differ.is_some(), "two diameters of copies should not be enough");
}

#[test]
#[ignore = "measurement"]
fn measure_pile_copy_distance() {
    for diameters in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16, 22] {
        let (differ, _) = pile_differs_at(diameters * DIAMETER as u64, 1_000);
        println!("{diameters:2} diameters copied: differ from tick {differ:?}");
    }
}
