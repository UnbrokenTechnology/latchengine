//! Chains of spheres held together by distance links.

mod common;

use common::mixed_pair::{one_mixed_server, sphere_states};
use common::mixed_scene::*;
use common::sand_scene::{params, Vel, DIAMETER, GRAVITY};
use latch_core::collision::{SleepParams, SphereBody, SphereParams};
use latch_core::scheduler::{Key, Simulation, TickInputs};

const PASSES: usize = 10;

/// Sand's gravity, no walls, no damping, no sleep.
fn air() -> SphereParams {
    SphereParams { gravity: [0, GRAVITY, 0], ..empty_space() }
}

/// Largest error of a link's length, in percent.
fn stretch(run: &MixedRun) -> f64 {
    run.link_lengths().iter().map(|l| 100.0 * (l - 1.0).abs()).fold(0.0, f64::max)
}

#[test]
fn a_hanging_chain_keeps_its_length() {
    for links in [10, 50, 200] {
        for ball in [1, 100, 1_000] {
            let mut run = MixedRun::new(chain(links, 2_000, ball, [0.0, -1.0, 0.0]), air(), order_free(PASSES));
            run.ticks(300);
            assert_eq!(stretch(&run), 0.0, "{links} links, ball {ball}");
            assert_eq!(run.state(links).0.y, -2_000 * links as i32);
        }
    }
}

/// Released 30° from the vertical. Off by the rounding of places to whole
/// units: at most 2 in a link of 2,000.
#[test]
fn a_swinging_chain_keeps_its_length_and_energy() {
    for (links, ball) in [(10, 1), (10, 100), (50, 1), (50, 100), (200, 100)] {
        let start = chain(links, 2_000, ball, [0.5, -0.75f64.sqrt(), 0.0]);
        let mut run = MixedRun::new(start, air(), order_free(PASSES));
        let before = chain_energy(&run, GRAVITY);
        let mut worst = 0.0f64;
        for _ in 0..1_000 {
            run.tick();
            worst = worst.max(stretch(&run));
        }
        let left = chain_energy(&run, GRAVITY) / before;
        println!("{links} links, ball {ball}: stretch {worst:.3}%, energy after 1,000 ticks {:.1}%", 100.0 * left);
        assert!(worst < 0.15, "{links} links, ball {ball}: stretched by {worst}%");
        assert!((0.9..1.1).contains(&left), "{links} links, ball {ball}: energy {left}");
    }
}

/// Dropped from the horizontal, a chain cracks like a whip and hits itself.
/// Links may give for a moment, but never for good.
#[test]
fn a_whipping_chain_recovers() {
    for (links, ball) in [(10, 1), (50, 1), (50, 100)] {
        let mut run = MixedRun::new(chain(links, 2_000, ball, [1.0, 0.0, 0.0]), air(), order_free(PASSES));
        let (mut worst, mut off) = (0.0f64, 0);
        for _ in 0..2_000 {
            run.tick();
            worst = worst.max(stretch(&run));
            off += usize::from(stretch(&run) > 1.0);
        }
        println!("{links} links, ball {ball}: worst stretch {worst:.1}%, over 1% in {off} of 2,000 ticks");
        assert!(worst < 15.0, "{links} links, ball {ball}: {worst}%");
        assert!(off < 40, "{links} links, ball {ball}: over 1% in {off} ticks");
    }
}

/// A net: links that close into rings, held at two corners. More links than
/// a chain could have, and some say the same twice.
#[test]
fn a_closed_net_holds() {
    const SIDE: u64 = 6;
    let mut net = MixedScene::default();
    for n in 0..SIDE * SIDE {
        let (row, col) = ((n / SIDE) as i32, (n % SIDE) as i32);
        let mass = if n == 0 || n == SIDE - 1 { SphereBody::IMMOVABLE } else { 1 };
        net.balls.push(Ball::new(n, [col * 2_000, 0, row * 2_000], 1_000, mass));
        if col > 0 {
            net.link(Key(n - 1), Key(n), 2_000);
        }
        if row > 0 {
            net.link(Key(n - SIDE), Key(n), 2_000);
        }
    }
    net.link(Key(7), Key(8), 2_000);
    let mut run = MixedRun::new(net, SphereParams { linear_damping: latch_core::Fraction::new(0.9), ..air() }, order_free(PASSES));
    let mut worst = 0.0f64;
    for _ in 0..600 {
        run.tick();
        worst = worst.max(stretch(&run));
    }
    println!("net: worst stretch {worst:.2}%");
    assert!(worst < 3.0, "{worst}%");
}

/// It falls on the floor, comes to rest and sleeps. Dragged by one end for
/// more than its length, all of it follows; left alone, it sleeps again.
#[test]
fn a_chain_on_the_floor_sleeps_and_wakes_as_a_whole() {
    let mut heap = chain(20, 2_000, 1, [0.6, 0.8, 0.0]);
    heap.balls[0].body.mass = 1;
    heap.balls.iter_mut().for_each(|b| b.pos[1] += 3_000);
    let walls = params(60 * DIAMETER);
    let mut sim = one_mixed_server(&heap, SphereParams { sleep: SleepParams::for_diameter(DIAMETER), ..walls }, order_free(PASSES));
    let asleep = |sim: &Simulation| sphere_states(sim).values().filter(|s| s.1.rest == 30).count();
    for _ in 0..1_500 {
        sim.tick(&TickInputs::new()).unwrap();
    }
    assert_eq!(asleep(&sim), 21, "asleep");
    let before = sphere_states(&sim);
    for _ in 0..200 {
        let mut pull = TickInputs::new();
        pull.set(Key(20), Vel { z: 400, ..Vel::ZERO });
        sim.tick(&pull).unwrap();
    }
    let after = sphere_states(&sim);
    for (key, (pos, _)) in &after {
        assert!(distance(*pos, before[key].0) > 10_000.0, "{key:?} was left behind");
    }
    for (_, link) in &heap.links {
        let error = distance(after[&link.a].0, after[&link.b].0) / f64::from(link.length) - 1.0;
        assert!(error.abs() < 0.02, "{link:?} is off by {error}");
    }
    for _ in 0..1_500 {
        sim.tick(&TickInputs::new()).unwrap();
    }
    assert_eq!(asleep(&sim), 21, "asleep again");
}

/// An immovable sphere passes nothing on: two chains that hang from the same
/// one swing as each does without the other.
#[test]
fn chains_that_share_a_support_do_not_feel_each_other() {
    let swing = |sides: &[i32]| {
        let mut scene = MixedScene::of(vec![Ball::new(0, [0, 40 * DIAMETER, 0], DIAMETER, SphereBody::IMMOVABLE)]);
        for &side in sides {
            let first = if side < 0 { 1 } else { 11 };
            for k in 0..5u64 {
                let pos = [side * (k as i32 + 1) * DIAMETER, 40 * DIAMETER, 0];
                scene.balls.push(Ball::new(first + k, pos, DIAMETER, 1 + 3 * k as u32));
                scene.link(Key(if k == 0 { 0 } else { first + k - 1 }), Key(first + k), DIAMETER);
            }
        }
        let mut run = MixedRun::new(scene, params(100 * DIAMETER), order_free(10));
        // Before the two meet below the support.
        run.ticks(10);
        run.states()
    };
    let (left, right, both) = (swing(&[-1]), swing(&[1]), swing(&[-1, 1]));
    assert!(left[&Key(5)].0.y < 40 * DIAMETER - 500, "the chain does not swing");
    for (key, state) in both {
        assert_eq!(Some(&state), left.get(&key).or(right.get(&key)), "sphere {key:?}");
    }
}
