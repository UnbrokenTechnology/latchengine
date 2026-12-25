//! The order-free solver keeps its buffers from tick to tick. They are
//! scratch space: a resolver that has just run a bigger, a smaller or a
//! quite different world gives the bits of one that has never run, and so
//! does a tick that is run again after going back.

mod common;

use common::mixed_scene::*;
use common::sand_scene::{lcg, params, Pos, Sand, Vel, DIAMETER};
use latch_core::collision::{DistanceLink, RegionResolver, ResolverConfig, SphereBody, SphereParams};
use latch_core::ecs::{EntityBuilder, World};
use latch_core::scheduler::{History, Key, Schedule, Simulation, System, TickInputs};
use latch_core::spawn as spawn_in;

/// A heap of `count` spheres thrown at the floor of its box, of unequal
/// masses or all alike, some of them in chains of four.
fn heap(count: usize, unequal: bool, chains: usize, seed: u64) -> MixedScene {
    let mut next = lcg(seed);
    let mut near = |bound: i32| next(2 * bound as u64 + 1) as i32 - bound;
    let mut scene = MixedScene::default();
    for i in 0..count {
        let at = |n: usize| (2 * n as i32 - 7) * DIAMETER / 2;
        let pos = [at(i % 8) + near(200), (i / 64 + 1) as i32 * DIAMETER + near(200), at(i / 8 % 8) + near(200)];
        let mass = if unequal { [1, 1_000, 3, 40, 1][i % 5] } else { 1 };
        let vel = [near(500) as i16, -500 + near(500) as i16, near(500) as i16];
        scene.balls.push(Ball::new(i as u64, pos, DIAMETER, mass).moving(vel));
    }
    for i in (0..4 * chains.min(count / 4)).filter(|i| i % 4 != 3) {
        scene.link(Key(i as u64), Key(i as u64 + 1), DIAMETER);
    }
    scene
}

fn model() -> SphereParams {
    params(5 * DIAMETER)
}

/// Run `world` one tick with `resolver` and with a new one from the same
/// state, and compare everything.
fn tick_like_new(world: &mut World, copies: Option<&World>, resolver: &mut RegionResolver, what: &str) {
    let step = |world: &mut World, resolver: &mut RegionResolver| match copies {
        Some(copies) => resolver.run_with_copies::<Sand>(world, copies).unwrap(),
        None => resolver.run::<Sand>(world).unwrap(),
    };
    let expected_stats = step(world, &mut RegionResolver::new(*resolver.params(), *resolver.config()));
    world.swap_buffers();
    let expected = states_by_key(world);
    // Back to the state before: `run` never writes the buffer it reads.
    world.swap_buffers();
    let stats = step(world, resolver);
    world.swap_buffers();
    assert!(expected_stats == stats && expected == states_by_key(world), "{what}: another result than with fresh memory");
}

#[test]
fn worlds_of_any_size_in_turn_give_the_bits_of_fresh_memory() {
    for (threads, iterations) in [(1, 10), (4, 10), (8, 1)] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut resolver = RegionResolver::new(model(), order_free(iterations));
            // Grow, shrink, grow; with and without unequal pairs and links.
            let scenes = [(200, true, 0), (1_500, false, 9), (90, true, 5), (2_600, true, 30), (0, false, 0), (1, false, 0), (1_900, true, 0)];
            let mut worlds: Vec<World> = scenes.iter().zip(1..).map(|(&(n, unequal, chains), seed)| heap(n, unequal, chains, seed).world(seed)).collect();
            for round in 0..12 {
                for (world, scene) in worlds.iter_mut().zip(scenes) {
                    tick_like_new(world, None, &mut resolver, &format!("{threads} threads, round {round}, {scene:?}"));
                }
            }
        });
    }
}

#[test]
fn border_copies_that_come_and_go_leave_nothing_behind() {
    let mut resolver = RegionResolver::new(model(), order_free(10));
    let mut world = heap(500, true, 4, 1).world(1);
    let copied = |count: usize| {
        let mut scene = heap(count, true, 0, 2);
        scene.balls.iter_mut().for_each(|b| (b.key, b.pos[1]) = (Key(b.key.0 + 10_000), b.pos[1] + 7 * DIAMETER));
        scene.world(3)
    };
    let (few, many) = (copied(60), copied(900));
    for round in 0..8 {
        for copies in [None, Some(&many), Some(&few), Some(&many)] {
            tick_like_new(&mut world, copies, &mut resolver, &format!("round {round}"));
        }
    }
}

fn simulation(scene: &MixedScene) -> Simulation {
    let config = ResolverConfig { order_free: true, ..ResolverConfig::default() };
    let mut resolver = RegionResolver::new(model(), config);
    let collision = System::new("collision")
        .reads::<Key>()
        .writes::<Pos>()
        .writes::<Vel>()
        .looks_up::<Pos>()
        .looks_up::<Vel>()
        .looks_up::<SphereBody>()
        .looks_up::<DistanceLink>()
        .run_world_with_copies(move |world, copies, _| {
            resolver.run_with_copies::<Sand>(world, copies)?;
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![collision]).unwrap(), 1);
    scene.balls.iter().for_each(|b| spawn(&mut sim, b));
    for &(key, link) in &scene.links {
        sim.spawn(key, EntityBuilder::new().with(link)).unwrap();
    }
    sim
}

fn spawn(sim: &mut Simulation, b: &Ball) {
    let vel = Vel { x: b.vel[0], y: b.vel[1], z: b.vel[2], ..Vel::ZERO };
    sim.spawn(b.key, EntityBuilder::new().with(Pos::at(b.pos)).with(vel).with(b.body)).unwrap();
}

/// The world grows to four times its size and shrinks again between ticks;
/// then the game goes back over all of it and runs the same ticks again,
/// each after one of another size.
#[test]
fn ticks_run_again_after_a_tick_of_another_size_give_the_same_bits() {
    let mut sim = simulation(&heap(400, true, 10, 5));
    let mut newcomers = heap(1_200, true, 0, 6).balls;
    newcomers.iter_mut().for_each(|b| (b.key, b.pos[1]) = (Key(b.key.0 + 10_000), b.pos[1] + 12 * DIAMETER));
    let change = |sim: &mut Simulation, tick: u64| match tick {
        5 => newcomers.iter().for_each(|b| spawn(sim, b)),
        10 => newcomers.iter().for_each(|b| sim.despawn(b.key).unwrap()),
        _ => {}
    };
    let mut history = History::new();
    let mut hashes = Vec::new();
    for tick in 0..15 {
        history.record(&sim);
        change(&mut sim, tick);
        sim.tick(&TickInputs::new()).unwrap();
        hashes.push((sim.state_hash(), sim.entity_count()));
    }
    let sizes: Vec<usize> = hashes.iter().map(|h| h.1).collect();
    assert!(sizes[7] > 3 * sizes[2] && sizes[2] == sizes[14], "{sizes:?}");
    // From a small world into the big one, from the end to the beginning, ...
    for back_to in [7, 2, 9, 0, 12, 4] {
        history.rewind(&mut sim, back_to).unwrap();
        for tick in back_to..15 {
            history.record(&sim);
            change(&mut sim, tick);
            sim.tick(&TickInputs::new()).unwrap();
            assert_eq!(hashes[tick as usize].0, sim.state_hash(), "back to {back_to}, tick {tick}");
        }
    }
}

/// Three chains lie on the floor, far apart. `asleep`: which of them sleep;
/// the others slide sideways, bending. A loose sphere leans on each: it feels
/// where the solver has the chain, even one that sleeps on.
fn chains(asleep: [bool; 3]) -> World {
    let mut world = World::new();
    for (chain, asleep) in (0..3u64).zip(asleep) {
        for k in 0..4u64 {
            let key = chain * 10 + k;
            let pos = Pos::at([k as i32 * DIAMETER, DIAMETER / 2, chain as i32 * 8 * DIAMETER]);
            let vel = if asleep { Vel { rest: model().sleep.ticks, ..Vel::ZERO } } else { Vel { z: 200 * k as i16, ..Vel::ZERO } };
            spawn_in!(world, Key(key), pos, vel, SphereBody { diameter: DIAMETER, mass: 1 + k as u32 });
            if k > 0 {
                spawn_in!(world, Key(1_000 + key), DistanceLink::new(Key(key - 1), Key(key), DIAMETER as u32));
            }
        }
        let beside = Pos::at([2 * DIAMETER, DIAMETER / 2, (chain as i32 * 8 + 1) * DIAMETER]);
        spawn_in!(world, Key(100 + chain), beside, Vel { z: -20, ..Vel::ZERO }, SphereBody { diameter: DIAMETER, mass: 1 });
    }
    world
}

/// A sleeping chain works where a moving one worked the tick before.
#[test]
fn a_sleeping_chain_takes_nothing_from_a_moving_one() {
    let mut resolver = RegionResolver::new(params(40 * DIAMETER), order_free(10));
    for asleep in [[true, false, false], [false, true, false], [true, true, false], [true; 3]] {
        tick_like_new(&mut chains([false; 3]), None, &mut resolver, "all move");
        let mut world = chains(asleep);
        let before = states_by_key(&world);
        tick_like_new(&mut world, None, &mut resolver, &format!("asleep: {asleep:?}"));
        for (key, state) in states_by_key(&world).into_iter().filter(|(key, _)| key.0 % 10 > 0 && key.0 < 100) {
            assert_eq!(state.0 == before[&key].0, asleep[key.0 as usize / 10], "sphere {key:?}, asleep: {asleep:?}");
        }
    }
}
