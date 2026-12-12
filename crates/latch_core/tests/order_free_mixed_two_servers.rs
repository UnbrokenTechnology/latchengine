//! Two servers with spheres of different sizes and masses, and with links,
//! give the bits of one server if and only if the copies reach far enough.
//! How far is now a length, and a linked group counts as one body.

mod common;

use common::mixed_pair::*;
use common::mixed_scene::*;
use common::sand_scene::GRAVITY;
use latch_core::collision::{RegionResolver, SphereParams};
use latch_core::scheduler::{Key, TickInputs};

const PASSES: usize = 10;

/// First tick at which the unequal queue on two servers differs from one.
fn queue_differs_at(reach: Reach, ticks: u64) -> Option<u64> {
    let (scene, border) = unequal_queue(QUEUE.0, QUEUE.1);
    let mut single = one_mixed_server(&scene, queue_space(), order_free(PASSES));
    let mut pair = MixedPair::new(&scene, queue_space(), order_free(PASSES), border, reach);
    first_mixed_difference(&mut pair, &mut single, ticks, queue_inputs, |_, _| {})
}

/// The exact boundary. In a row of touching spheres the copies must reach
/// the centre of the tenth past the border (10 passes), wherever the sizes
/// put it: one unit (10 µm) less, and that sphere is missing.
#[test]
fn an_unequal_queue_needs_copies_up_to_the_tenth_sphere() {
    let (scene, border) = unequal_queue(QUEUE.0, QUEUE.1);
    let from_border = |n: u64| f64::from((scene.balls[n as usize].pos[0] - border).abs());
    let needed = from_border(QUEUE.1 - PASSES as u64).max(from_border(QUEUE.1 + PASSES as u64 - 1));
    assert_eq!(queue_differs_at(Reach::Spheres(needed), 3_000), None);
    assert_eq!(queue_differs_at(Reach::Spheres(needed - 1.0), 3_000), Some(0));
    // The rule for any scene asks for more than this row needs.
    let rule = RegionResolver::new(queue_space(), order_free(PASSES)).copy_distance(900_000, 20_000);
    println!("needed {needed}, rule {rule}");
    assert!(needed < rule as f64);
}

#[test]
fn an_unequal_queue_fails_with_nine_spheres() {
    for copied in 0..PASSES {
        assert!(queue_differs_at(Reach::Nearest(copied), 500).is_some(), "{copied} should not be enough");
    }
    assert_eq!(queue_differs_at(Reach::Nearest(PASSES), 3_000), None);
}

/// Heavy and light spheres in turn, 1,000 : 1, so every push goes through
/// light ones. Those solve both their contacts at once, but still tell their
/// neighbours a pass later: ten spheres are enough, and nine are not.
#[test]
fn heavy_and_light_in_turn_need_ten_spheres_too() {
    let scene = in_turn(IN_TURN);
    let differs_at = |copied| {
        let mut single = one_mixed_server(&scene, empty_space(), order_free(PASSES));
        let mut pair = MixedPair::new(&scene, empty_space(), order_free(PASSES), 0, Reach::Nearest(copied));
        first_mixed_difference(&mut pair, &mut single, 2_000, in_turn_inputs, |_, _| {})
    };
    assert_eq!(differs_at(PASSES), None);
    for copied in [0, 3, 6, 9] {
        let at = differs_at(copied);
        println!("{copied} copied: differs from tick {at:?}");
        assert!(at.is_some(), "{copied} should not be enough");
    }
}

/// A block of mixed spheres collapses across the border and falls asleep.
#[test]
fn a_mixed_pile_agrees_at_the_distance_the_rule_gives() {
    let scene = mixed_pile(1_200, [-40_000, 0, -5_000], [40_000, 5_000], 1);
    let params = boxed(150_000, 5_000);
    // Near one end of the block, where it runs out to the side: there many
    // spheres change servers.
    const BORDER: i32 = 34_000;
    let differs_at = |distance: f64| {
        let mut single = one_mixed_server(&scene, params, order_free(PASSES));
        let mut pair = MixedPair::new(&scene, params, order_free(PASSES), BORDER, Reach::Groups(distance));
        let mut fastest = 0.0f64;
        let differs = first_mixed_difference(&mut pair, &mut single, 600, |_| TickInputs::new(), |_, pair| {
            for (_, v) in pair.states().values() {
                let step = [f64::from(v.x), f64::from(v.y + GRAVITY), f64::from(v.z)];
                fastest = fastest.max(step.iter().map(|c| c * c).sum::<f64>().sqrt());
            }
        });
        (differs, fastest, pair.handed_over)
    };
    const FASTEST: u32 = 1_500;
    let rule = RegionResolver::new(params, order_free(PASSES)).copy_distance(7_500, FASTEST);
    let (differs, fastest, handed_over) = differs_at(rule as f64);
    println!("rule {rule}, fastest {fastest:.0}, {handed_over} handed over");
    assert_eq!(differs, None);
    assert!(fastest < f64::from(FASTEST), "faster than the rule was told: {fastest}");
    assert!(handed_over > 10);
    assert!(differs_at(8_000.0).0.is_some(), "one big sphere deep should not be enough");
}

/// A heavy ball on a chain of 30 links swings to and fro across the border.
/// Contacts play no part, so only the links set the depth: all of them.
#[test]
fn a_swinging_chain_must_be_copied_whole() {
    let scene = chain(30, 2_000, 100, [0.8, -0.6, 0.0]);
    let params = SphereParams { gravity: [0, GRAVITY, 0], ..empty_space() };
    let run = |reach| {
        let mut single = one_mixed_server(&scene, params, order_free(PASSES));
        let mut pair = MixedPair::new(&scene, params, order_free(PASSES), 0, reach);
        let differs = first_mixed_difference(&mut pair, &mut single, 1_500, |_| TickInputs::new(), |_, _| {});
        (differs, pair.handed_over)
    };
    let (differs, handed_over) = run(Reach::Groups(1.0));
    assert_eq!(differs, None);
    assert!(handed_over > 100, "the chain did not cross");
    for copied in [10, 20, 29] {
        let (differs, _) = run(Reach::Nearest(copied));
        println!("{copied} of the chain's 31 spheres copied: differs from tick {differs:?}");
        assert!(differs.is_some(), "{copied} should not be enough");
    }
}

/// A chain is dragged over sand, across the border. Grains under its far end
/// matter too: the distance goes on from each sphere of the chain.
#[test]
fn a_chain_pulled_over_sand_agrees() {
    let scene = chain_on_sand();
    let params = boxed(80_000, 5_000);
    let run = |reach| {
        let mut single = one_mixed_server(&scene, params, order_free(PASSES));
        let mut pair = MixedPair::new(&scene, params, order_free(PASSES), 0, reach);
        let mut most = 0;
        let differs = first_mixed_difference(&mut pair, &mut single, 450, pull_inputs, |_, pair| {
            most = most.max(pair.copied[0].len().max(pair.copied[1].len()));
        });
        let chain_moved = sphere_states(&single)[&PULLED].0.x;
        (differs, most, chain_moved)
    };
    for distance in [30_000.0, 20_000.0] {
        let (differs, most, at) = run(Reach::Groups(distance));
        println!("groups, {distance}: differs {differs:?}, at most {most} copies, ball ends at {at}");
        if distance == 30_000.0 {
            assert_eq!(differs, None);
            assert!(at > 10_000, "the ball did not cross: {at}");
        }
    }
    let (differs, most, _) = run(Reach::Spheres(30_000.0));
    println!("spheres, 30000: differs {differs:?}, at most {most} copies");
    assert!(differs.is_some(), "taking the chain's spheres one by one should not be enough");
}

#[test]
fn keys_of_links_and_spheres_do_not_clash() {
    assert!(chain_on_sand().balls.iter().all(|b| b.key < Key(LINK_KEYS)));
}
