//! Issue #63: can a push that crosses the edge of an impact estimate make
//! momentum or energy? Attacks on the impact record ("What the record can
//! and cannot make" in `docs/order-free-solver.md`).
//!
//! With `impact_holds` (the default) the bodies and what their records hold
//! never have more momentum or energy than the bodies started with; the
//! tests here try to break that. Two earlier accounts let a row move on the
//! account of its pusher (lending, in full or capped by the row's energy).
//! Both made momentum when the pusher was gone and were removed; the first
//! test is the case that showed it.
mod common;

use common::mixed_scene::State;
use common::mixed_scene::*;
use common::sand_scene::{Pos, Sand, Vel};
use latch_core::collision::{
    GrainComponents, RegionResolver, ResolverConfig, SleepParams, SphereBody, SphereParams,
};
use latch_core::ecs::World;
use latch_core::scheduler::Key;
use latch_core::spawn;

/// The floor of `order_free_impacts`: gravity, sleep, no friction.
fn floor() -> SphereParams {
    let mut params = empty_space();
    params.gravity = [0, -50, 0];
    params.sleep = SleepParams::for_diameter(2000);
    params.walls.min[1] = 0;
    params.tangent_friction = latch_core::Fraction::NONE;
    params
}

/// Key of the heavy body at the far end of `row`.
const FAR: u64 = 99_999;

/// A heavy body (key 1) about to hit `lights` touching light ones, with a
/// heavy body at rest (key `FAR`) at the far end. All on the floor.
fn row(lights: i32, mass: u32, speed: i16) -> MixedScene {
    let mut balls = vec![Ball::new(1, [-2_100, 0, 0], 2_000, mass).moving([speed, 0, 0])];
    balls.extend((0..lights).map(|l| Ball::new(2 + l as u64, [l * 2_000, 0, 0], 2_000, 1)));
    balls.push(Ball::new(FAR, [2_000 * lights, 0, 0], 2_000, mass));
    MixedScene::of(balls)
}

/// "held" (the default: impact records that hold a push) or "off" (no
/// impact records).
fn config(account: &str) -> ResolverConfig {
    // `COMPARE=off` runs every test without records, to see which of its
    // failures the held push is not the cause of.
    let other = std::env::var("COMPARE").ok();
    let account = other.as_deref().unwrap_or(account);
    ResolverConfig {
        impact_holds: account == "held",
        ..order_free(10)
    }
}

/// Everything but body 1 asleep, as a row that has lain there for a while.
fn asleep(scene: MixedScene, params: SphereParams, config: ResolverConfig) -> MixedRun {
    let mut world = World::new();
    for b in &scene.balls {
        let [x, y, z] = b.vel;
        let rest = if b.vel == [0; 3] {
            params.sleep.ticks
        } else {
            0
        };
        spawn!(
            world,
            b.key,
            Pos::at(b.pos),
            Vel {
                x,
                y,
                z,
                rest,
                ..Vel::ZERO
            },
            b.body
        );
    }
    let mut run = MixedRun::new(scene, params, config);
    run.world = world;
    run
}

/// Mass times velocity along x and mass times squared speed, both with the
/// remainders below one unit, over all bodies that can move.
fn exact(run: &MixedRun) -> (f64, f64) {
    let states = run.states();
    let (mut momentum, mut energy) = (0., 0.);
    for b in run
        .scene
        .balls
        .iter()
        .filter(|b| b.body.mass != SphereBody::IMMOVABLE)
    {
        let (p, v) = states[&b.key];
        let v = Sand::load(p, v)
            .exact_velocity()
            .map(|c| f64::from(c) / 256.);
        momentum += f64::from(b.body.mass) * v[0];
        energy += f64::from(b.body.mass) * v.iter().map(|c| c * c).sum::<f64>();
    }
    (momentum, energy)
}

/// Half a unit of velocity for every unit of mass: what whole-number
/// velocities and the passes' rounding explain (as in `order_free_impacts`).
fn rounding(run: &MixedRun) -> f64 {
    0.5 * run
        .scene
        .balls
        .iter()
        .filter(|b| b.body.mass != SphereBody::IMMOVABLE)
        .map(|b| f64::from(b.body.mass))
        .sum::<f64>()
}

/// The run with every body's state passed through `change`, as a game
/// would set a velocity or take a body out (`None`).
fn changed(run: MixedRun, change: impl Fn(Key, State) -> Option<State>) -> MixedRun {
    let states = run.states();
    let mut scene = run.scene;
    let mut world = World::new();
    scene.balls.retain(|b| match change(b.key, states[&b.key]) {
        Some((p, v)) => {
            spawn!(world, b.key, p, v, b.body);
            true
        }
        None => false,
    });
    MixedRun {
        world,
        resolver: RegionResolver::new(*run.resolver.params(), *run.resolver.config()),
        scene,
        stats: run.stats,
    }
}

/// Momentum (all axes) and energy of the bodies, with the remainders, and
/// the momentum and energy their records hold. Energy is mass times
/// squared speed, plus twice mass times height times `gravity`.
struct Ledger {
    momentum: [f64; 3],
    energy: f64,
    held: [f64; 3],
    budget: f64,
    fastest: f64,
    /// The longest any record has held what it holds, in ticks.
    waited: u32,
}

fn ledger(run: &MixedRun, gravity: f64) -> Ledger {
    let states = run.states();
    let mut l = Ledger {
        momentum: [0.; 3],
        energy: 0.,
        held: [0.; 3],
        budget: 0.,
        fastest: 0.,
        waited: 0,
    };
    for b in run
        .scene
        .balls
        .iter()
        .filter(|b| b.body.mass != SphereBody::IMMOVABLE)
    {
        let (p, v) = states[&b.key];
        let exact = Sand::load(p, v)
            .exact_velocity()
            .map(|c| f64::from(c) / 256.);
        let mass = f64::from(b.body.mass);
        for k in 0..3 {
            l.momentum[k] += mass * exact[k];
            l.held[k] += f64::from(v.record.held[k]) / 256.;
        }
        let speed = exact.iter().map(|c| c * c).sum::<f64>();
        l.energy += mass * (speed + 2. * gravity * f64::from(p.y));
        l.budget += v.record.energy() as f64 / 65_536.;
        if v.record.held != [0; 3] {
            l.waited = l.waited.max(v.record.waited);
        }
        l.fastest = l.fastest.max(speed.sqrt());
    }
    l
}

/// A heavy body hits a row and is taken out of the world while the push is
/// on its way. What the rest of the row has can only be what the heavy body
/// gave up. (With lending the row went on to the speed the two would have
/// had together: 145,165 of momentum from nothing when the pusher went
/// after tick 2, having given 8,176. Lending capped by the row's energy
/// made 32,101. Both are removed.) Without records nothing is made either.
#[test]
fn a_row_cannot_keep_the_push_of_a_body_that_is_gone() {
    let gain = |account: &str, lights: i32, at: usize| {
        let mut run = asleep(row(lights, 1000, 300), floor(), config(account));
        let start = exact(&run).0;
        run.ticks(at);
        let pusher = Sand::load(run.state(1).0, run.state(1).1).exact_velocity()[0];
        let given = start - 1000. * f64::from(pusher) / 256.;
        let mut run = changed(run, |k, s| (k != Key(1)).then_some(s));
        let (mut most, slack) = (f64::MIN, rounding(&run));
        for _ in 0..300 {
            run.tick();
            most = most.max(exact(&run).0 - given);
        }
        (most, slack)
    };
    for lights in [48, 96] {
        for at in [1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 16, 20, 30, 40, 80] {
            let (most, slack) = gain("held", lights, at);
            assert!(most <= slack, "{lights} lights, pusher gone after tick {at}: the row has {most:.0} more than it was given");
        }
    }
    let (off, slack) = gain("off", 48, 2);
    assert!(
        off <= slack,
        "without records the row has {off:.0} more than it was given"
    );
}

/// The ledger over a run: bodies and records together never have more
/// momentum along x or more energy than at the start, and the bodies alone
/// never have more than both together. Returns the largest momentum and
/// energy above the start (as shares of the start) and the most held.
fn watch(mut run: MixedRun, ticks: usize, name: &str) -> (f64, f64, f64) {
    let start = ledger(&run, 0.);
    let slack = rounding(&run);
    let (mut over, mut risen, mut held) = (f64::MIN, f64::MIN, 0f64);
    for tick in 1..=ticks {
        run.tick();
        let now = ledger(&run, 0.);
        let with_held = now.momentum[0] + now.held[0];
        assert!(
            with_held <= start.momentum[0] + slack,
            "{name} tick {tick}: momentum {with_held} of {}",
            start.momentum[0]
        );
        assert!(
            now.energy + now.budget <= start.energy * (1. + 2e-4),
            "{name} tick {tick}: energy {} of {}",
            now.energy + now.budget,
            start.energy
        );
        over = over.max(now.momentum[0] - start.momentum[0]);
        risen = risen.max(now.energy / start.energy - 1.);
        held = held.max(now.held[0]);
    }
    (over / start.momentum[0].abs().max(1.), risen, held)
}

// The slow pushes of the issue, awake and asleep, short and long.
#[test]
fn a_held_push_never_has_more_than_the_start() {
    for (lights, speed) in [(48, 300), (96, 300), (192, 300), (48, 120), (96, 450)] {
        let (over, risen, held) = watch(
            asleep(row(lights, 1000, speed), floor(), config("held")),
            1_500,
            "asleep",
        );
        assert!(
            over <= 0.002 && risen <= 0.,
            "{lights} at {speed}: momentum {over}, energy {risen}"
        );
        assert!(held > 0., "{lights} at {speed}: nothing was ever held");
        let free = MixedRun::new(row(lights, 1000, speed), empty_space(), config("held"));
        let (over, risen, _) = watch(free, 1_500, "free");
        assert!(
            over <= 0.002 && risen <= 0.,
            "free {lights} at {speed}: momentum {over}, energy {risen}"
        );
    }
}

/// A row hit from both ends at once at 300, for 2,000 ticks: the most
/// momentum along the row that bodies and records had together (there is
/// none at the start), the most energy as a share of the start, the fastest
/// body with its tick and velocity, and the energy left.
struct HeadOn {
    net: f64,
    energy: f64,
    fastest: (f64, usize, [f64; 3]),
    left: f64,
    /// Momentum along the row at the end, and the ticks on which it was
    /// more than rounding explains.
    end: f64,
    ticks: usize,
    /// The most a record held at any time, and the last tick one did.
    held: (f64, usize),
}

fn head_on(lights: i32, sleeping: bool, account: &str) -> HeadOn {
    let mut scene = row(lights, 1000, 300);
    scene.balls.last_mut().unwrap().pos[0] += 100;
    scene.balls.last_mut().unwrap().vel = [-300, 0, 0];
    let mut run = if sleeping {
        asleep(scene, floor(), config(account))
    } else {
        MixedRun::new(scene, floor(), config(account))
    };
    let start = ledger(&run, 0.);
    let mut out = HeadOn {
        net: 0.,
        energy: 0.,
        fastest: (0., 0, [0.; 3]),
        left: 0.,
        end: 0.,
        ticks: 0,
        held: (0., 0),
    };
    let slack = rounding(&run);
    for tick in 1..=2_000 {
        run.tick();
        let now = ledger(&run, 0.);
        out.net = out.net.max((now.momentum[0] + now.held[0]).abs());
        out.energy = out.energy.max((now.energy + now.budget) / start.energy);
        if now.fastest > out.fastest.0 {
            let states = run.states();
            let speed = |s: &State| {
                Sand::load(s.0, s.1)
                    .exact_velocity()
                    .map(|c| f64::from(c) / 256.)
            };
            let size = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>();
            let most = states
                .values()
                .map(speed)
                .max_by(|a, b| size(*a).total_cmp(&size(*b)))
                .unwrap();
            out.fastest = (now.fastest, tick, most);
        }
        out.left = now.energy / start.energy;
        out.end = now.momentum[0] + now.held[0];
        out.ticks += usize::from(out.end.abs() > slack);
        if now.held != [0.; 3] {
            out.held = (out.held.0.max(now.held[0].abs()), tick);
        }
    }
    out
}

// Hit from both ends at once. The row is crushed between the two heavy
// bodies. The energy never rises. Momentum along the row is not kept, with
// or without records: see "Head-on" in `docs/order-free-solver.md` and the
// ignored `head_on_table`. It is never more than one side brought.
#[test]
fn pushes_from_both_ends_make_no_energy() {
    for lights in [30, 48, 96, 97] {
        for sleeping in [true, false] {
            let hit = head_on(lights, sleeping, "held");
            assert!(
                hit.energy <= 1. + 2e-4,
                "{lights} lights, asleep {sleeping}: energy {} of the start",
                hit.energy
            );
            assert!(
                hit.net <= 300_000. + 0.5 * f64::from(2_000 + lights),
                "{lights} lights, asleep {sleeping}: momentum {} from none",
                hit.net
            );
        }
    }
}

/// The head-on figures of the PR, with and without records.
#[test]
#[ignore = "measurement"]
fn head_on_table() {
    for lights in [30, 48, 96, 97, 192] {
        for sleeping in [true, false] {
            for account in ["held", "off"] {
                let hit = head_on(lights, sleeping, account);
                println!(
                    "HEADON {account} {lights} lights asleep {sleeping}: most momentum from none {:.0} of 300,000 a side (above rounding on {} ticks), at the end {:.0}, most energy {:.5}, left {:.4}, fastest body {:.0} at tick {} {:?}, most held {:.0}, last held at tick {}",
                    hit.net, hit.ticks, hit.end, hit.energy, hit.left, hit.fastest.0, hit.fastest.1, hit.fastest.2.map(|c| c.round()), hit.held.0, hit.held.1
                );
            }
        }
    }
}

// A motor: the pusher is set back to its speed every tick for 3,000 ticks
// (a strike in every tick). The row may take what the motor puts in and no
// more, and nothing in it may get faster than the motor.
#[test]
fn a_strike_in_every_tick_adds_only_what_the_striker_brings() {
    for lights in [48, 96] {
        let mut run = asleep(row(lights, 1000, 300), floor(), config("held"));
        let start = ledger(&run, 0.);
        let (mut brought, mut worked) = (start.momentum[0], start.energy);
        let slack = rounding(&run);
        for tick in 1..=3_000 {
            run.tick();
            let now = ledger(&run, 0.);
            assert!(
                now.momentum[0] + now.held[0] <= brought + slack,
                "{lights} lights, tick {tick}: momentum {} of {brought}",
                now.momentum[0] + now.held[0]
            );
            assert!(
                now.energy + now.budget <= worked * (1. + 2e-4),
                "{lights} lights, tick {tick}: energy {} of {worked}",
                now.energy + now.budget
            );
            assert!(
                now.fastest <= 303.,
                "{lights} lights, tick {tick}: a body at {}",
                now.fastest
            );
            let before = Sand::load(run.state(1).0, run.state(1).1)
                .exact_velocity()
                .map(|c| f64::from(c) / 256.);
            brought += 1000. * (300. - before[0]);
            worked += 1000. * (300. * 300. - before.iter().map(|c| c * c).sum::<f64>());
            run = changed(run, |k, (p, v)| {
                Some((
                    p,
                    if k == Key(1) {
                        Vel {
                            x: 300,
                            y: 0,
                            z: 0,
                            frac: [0; 3],
                            ..v
                        }
                    } else {
                        v
                    },
                ))
            });
        }
        let end = ledger(&run, 0.);
        assert!(
            end.held[0].abs() <= slack,
            "{lights} lights: still held {}",
            end.held[0]
        );
        assert!(
            run.state(FAR).1.x >= 295,
            "{lights} lights: far end {:?}",
            run.state(FAR).1
        );
    }
}

// Wedged: the row ends at a body that cannot move, and a motor sets the
// pusher back to its speed every third tick. Everything the motor brings
// ends in the immovable body; the lights must not gather energy beyond
// what the motor put in, or leave the row.
#[test]
fn a_row_wedged_against_an_immovable_body_does_not_wind_up() {
    for lights in [12, 48, 96] {
        let mut scene = row(lights, 1000, 300);
        scene.balls.last_mut().unwrap().body.mass = SphereBody::IMMOVABLE;
        let mut run = asleep(scene, floor(), config("held"));
        let mut worked = ledger(&run, 0.).energy;
        let mut most = 0f64;
        for tick in 1..=3_000 {
            run.tick();
            let now = ledger(&run, 0.);
            assert!(
                now.energy + now.budget <= worked * (1. + 2e-4),
                "{lights} lights, tick {tick}: energy {} of {worked}",
                now.energy + now.budget
            );
            // Never more than the pusher at its speed and every light as fast.
            most = most.max(now.energy + now.budget);
            assert!(
                now.held[0] <= 1000. * 300. + f64::from(lights) * 300.,
                "{lights} lights, tick {tick}: held {}",
                now.held[0]
            );
            if tick % 3 == 0 {
                let before = Sand::load(run.state(1).0, run.state(1).1)
                    .exact_velocity()
                    .map(|c| f64::from(c) / 256.);
                worked += 1000. * (300. * 300. - before.iter().map(|c| c * c).sum::<f64>()).max(0.);
                run = changed(run, |k, (p, v)| {
                    Some((
                        p,
                        if k == Key(1) {
                            Vel {
                                x: 300,
                                y: 0,
                                z: 0,
                                frac: [0; 3],
                                ..v
                            }
                        } else {
                            v
                        },
                    ))
                });
            }
        }
        println!("WEDGED {lights} lights: most energy {:.3} of the pusher's at its speed, the motor put in {:.1}", most / 9e7, worked / 9e7);
    }
}

/// `count` light bodies on a circle that touch their neighbours, every
/// `heavy`-th one heavy, in the plane y = 0.
fn ring(count: usize, heavy: usize) -> MixedScene {
    let radius = 2_000. / (2. * (std::f64::consts::PI / count as f64).sin());
    let balls = (0..count).map(|n| {
        let angle = std::f64::consts::TAU * n as f64 / count as f64;
        let mass = if n % heavy == 0 { 1000 } else { 1 };
        Ball::new(
            1 + n as u64,
            [
                (radius * angle.cos()).round() as i32,
                0,
                (radius * angle.sin()).round() as i32,
            ],
            2_000,
            mass,
        )
    });
    MixedScene::of(balls.collect())
}

// A closed loop: every body pushes the next and the last pushes the first,
// so a push that fed itself would go round and grow. One heavy body is
// started along the ring, awake and asleep, free and on the floor.
#[test]
fn a_push_round_a_closed_ring_does_not_feed_itself() {
    for (count, heavy) in [(40, 20), (64, 16), (120, 40), (200, 100)] {
        for on_floor in [false, true] {
            let mut scene = ring(count, heavy);
            scene.balls[0].vel = [0, 0, 300];
            let run = if on_floor {
                asleep(scene, floor(), config("held"))
            } else {
                MixedRun::new(scene, empty_space(), config("held"))
            };
            let mut run = run;
            let start = ledger(&run, 0.);
            let mut low = start.energy;
            for tick in 1..=3_000 {
                run.tick();
                let now = ledger(&run, 0.);
                let all = now.energy + now.budget;
                assert!(
                    all <= low * (1. + 2e-4) + 1e-4 * start.energy,
                    "ring {count}/{heavy} floor {on_floor}, tick {tick}: energy {all} after {low}"
                );
                low = low.min(all);
                let size = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>().sqrt();
                let sum = [0, 1, 2].map(|k| now.momentum[k] + now.held[k]);
                assert!(
                    size(sum) <= size(start.momentum) + rounding(&run),
                    "ring {count}/{heavy} floor {on_floor}, tick {tick}: momentum {sum:?}"
                );
            }
        }
    }
}

// How long a push can be out of the bodies: at most 64 ticks
// (`ImpactRecord::waited`). Head-on rows used to hold pushes for 2,000
// ticks and more. First the age itself, in the scenes that hold longest;
// then what it stands for: every body is stopped while a push is on its
// way (the records are left as they are), so nothing new is given up, and
// 64 ticks later nothing is held any more. What the bodies have by then
// can only be what was held, with no more energy than came with it.
#[test]
fn nothing_is_held_for_longer_than_sixty_four_ticks() {
    let both = |lights: i32| {
        let mut scene = row(lights, 1000, 300);
        scene.balls.last_mut().unwrap().pos[0] += 100;
        scene.balls.last_mut().unwrap().vel = [-300, 0, 0];
        scene
    };
    let wedged = |lights: i32| {
        let mut scene = row(lights, 1000, 300);
        scene.balls.last_mut().unwrap().body.mass = SphereBody::IMMOVABLE;
        scene
    };
    for (name, scene) in [
        ("row 96", row(96, 1000, 300)),
        ("row 192", row(192, 1000, 300)),
        ("head-on 48", both(48)),
        ("head-on 192", both(192)),
        ("wedged 48", wedged(48)),
    ] {
        let mut run = asleep(scene, floor(), config("held"));
        let (mut most, mut held) = (0, false);
        for tick in 1..=2_000 {
            run.tick();
            let now = ledger(&run, 0.);
            held |= now.held != [0.; 3];
            most = most.max(now.waited);
            assert!(
                now.waited < 64,
                "{name}, tick {tick}: held for {} ticks",
                now.waited
            );
        }
        assert!(held, "{name}: nothing was ever held");
        println!("WAITED {name}: at most {most} ticks");
    }
    for (lights, at) in [(96, 5), (96, 8), (192, 6), (192, 20)] {
        let mut run = asleep(row(lights, 1000, 300), floor(), config("held"));
        run.ticks(at);
        let stopped = changed(run, |_, (p, v)| {
            Some((
                p,
                Vel {
                    x: 0,
                    y: 0,
                    z: 0,
                    frac: [0; 3],
                    ..v
                },
            ))
        });
        let mut run = stopped;
        let start = ledger(&run, 0.);
        assert!(
            start.held[0] > 1_000.,
            "{lights} lights, tick {at}: held {}",
            start.held[0]
        );
        assert_eq!(start.momentum, [0.; 3]);
        let mut last = 0;
        for tick in 1..=200 {
            run.tick();
            let now = ledger(&run, 0.);
            if now.held != [0.; 3] {
                last = tick;
            }
            assert!(
                now.momentum[0] + now.held[0] <= start.held[0] + rounding(&run),
                "{lights} lights, stopped at {at}, tick {tick}: {} from {} held",
                now.momentum[0] + now.held[0],
                start.held[0]
            );
            assert!(
                now.energy + now.budget <= start.budget * (1. + 2e-4) + 1.,
                "{lights} lights, stopped at {at}, tick {tick}: energy {} from {}",
                now.energy + now.budget,
                start.budget
            );
        }
        let end = ledger(&run, 0.);
        println!("STOPPED {lights} lights at tick {at}: held {:.0}, last held {last} ticks later, the bodies then have {:.0}", start.held[0], end.momentum[0]);
        assert!(
            last <= 64,
            "{lights} lights, stopped at {at}: still held {last} ticks later"
        );
    }
}

/// A pyramid of light bodies on the floor, `base` wide, with a heavy body
/// coming from the left at `speed`.
fn pyramid(base: i32, speed: i16) -> MixedScene {
    let mut balls = vec![Ball::new(1, [-2_200, 0, 0], 2_000, 1000).moving([speed, 0, 0])];
    let mut key = 2;
    for level in 0..base {
        for n in 0..base - level {
            balls.push(Ball::new(
                key,
                [n * 2_000 + level * 1_000, level * 1_732, 0],
                2_000,
                if (n + level) % 7 == 3 { 30 } else { 1 },
            ));
            key += 1;
        }
    }
    balls.push(Ball::new(key, [base * 2_000 + 200, 0, 0], 2_000, 1000));
    MixedScene::of(balls)
}

/// The most mechanical energy (motion and height) of a struck pyramid over
/// 1,500 ticks as a share of the start, without and with what the records
/// may still give.
fn pyramid_peak(base: i32, speed: i16, sleeping: bool, account: &str) -> (f64, f64) {
    let mut params = floor();
    params.tangent_friction = latch_core::Fraction::new(0.2);
    let scene = pyramid(base, speed);
    let mut run = if sleeping {
        asleep(scene, params, config(account))
    } else {
        MixedRun::new(scene, params, config(account))
    };
    let start = ledger(&run, 50.);
    let (mut bodies, mut all) = (f64::MIN, f64::MIN);
    for _ in 1..=1_500 {
        run.tick();
        let now = ledger(&run, 50.);
        bodies = bodies.max(now.energy / start.energy);
        all = all.max((now.energy + now.budget) / start.energy);
    }
    (bodies, all)
}

// Piles: every body has several pushers and pushes several, so the masses
// in the records count bodies more than once. Whatever they say, a strike
// may not leave the pile with more energy than the striker brought and the
// pile's height gives, awake or asleep, slow or fast.
//
// The solver without records is the measure: moving bodies out of overlaps
// lifts them, so a struck pyramid gains up to 1.5% of height there too
// (12 wide at 300, awake). With records the bodies may have no more than
// that and 0.5% of the start, and with what the records may still give
// (which counts energy the strike has lost already) no more than 2%.
#[test]
fn a_pyramid_struck_from_the_side_gains_nothing() {
    for (base, speed) in [
        (6, 300),
        (12, 300),
        (20, 300),
        (12, 120),
        (12, 480),
        (20, 3_000),
    ] {
        for sleeping in [false, true] {
            let (bodies, all) = pyramid_peak(base, speed, sleeping, "held");
            let (without, _) = pyramid_peak(base, speed, sleeping, "off");
            println!(
                "PYRAMID {base} at {speed}, asleep {sleeping}: most energy {bodies:.5} of the start, {all:.5} with what the records may give, {without:.5} without records"
            );
            assert!(
                bodies <= without.max(1.) + 0.005,
                "pyramid {base} at {speed}, asleep {sleeping}: energy {bodies} of the start, {without} without records"
            );
            assert!(
                all <= without.max(1.) + 0.02,
                "pyramid {base} at {speed}, asleep {sleeping}: energy {all} of the start with the records"
            );
        }
    }
}

// Bodies that fall asleep, or are taken out, while they hold a push: what
// they held is gone, and nothing takes its place. With friction and
// damping every row here comes to rest.
#[test]
fn what_a_sleeping_or_removed_body_held_is_lost_not_made() {
    for lights in [48, 96] {
        let mut params = floor();
        (params.tangent_friction, params.linear_damping) = (latch_core::Fraction::new(0.2), latch_core::Fraction::new(0.97));
        let mut run = asleep(row(lights, 1000, 300), params, config("held"));
        let start = ledger(&run, 0.);
        let (mut low, mut held) = (start.energy, false);
        for tick in 1..=1_500 {
            run.tick();
            // Take out every body that holds anything, every 7th tick.
            if tick % 7 == 0 && tick < 200 {
                run = changed(run, |k, s| {
                    (s.1.record.held == [0; 3] || k == Key(1) || k == Key(FAR)).then_some(s)
                });
            }
            let now = ledger(&run, 0.);
            held |= now.held[0] != 0.;
            assert!(
                now.energy + now.budget <= low * (1. + 2e-4),
                "{lights} lights, tick {tick}: energy {} after {low}",
                now.energy + now.budget
            );
            low = low.min(now.energy + now.budget);
            assert!(
                now.momentum[0] + now.held[0] <= start.momentum[0] + rounding(&run),
                "{lights} lights, tick {tick}"
            );
        }
        assert!(held, "{lights} lights: nothing was ever held");
        let end = ledger(&run, 0.);
        assert!(
            end.energy < 1. && end.held == [0.; 3] && end.budget == 0.,
            "{lights} lights: not at rest, energy {} held {:?}",
            end.energy,
            end.held
        );
    }
}

// A push that is held while it crosses a border between two servers: both
// must hold the same and hand on the same, at any place along the row.
#[test]
fn a_held_push_across_a_border_agrees_with_one_server() {
    use common::mixed_pair::{first_mixed_difference, one_mixed_server, MixedPair, Reach};
    use latch_core::scheduler::TickInputs;
    for (lights, ticks) in [(96, 45), (192, 70)] {
        let (scene, params, config) = (row(lights, 1000, 300), floor(), config("held"));
        let resolver = RegionResolver::new(params, config);
        let distance = resolver.copy_distance(2000, 600);
        for border in [
            1_000,
            15_000,
            33_000,
            63_000,
            95_000,
            127_000,
            2_000 * lights - 1_000,
        ] {
            let mut single = one_mixed_server(&scene, params, config);
            let mut pair = MixedPair::new(
                &scene,
                params,
                config,
                border,
                Reach::Groups(distance as f64),
            );
            let mut held = false;
            let differs = first_mixed_difference(
                &mut pair,
                &mut single,
                ticks,
                |_| TickInputs::new(),
                |_, pair| {
                    held |= pair.states().values().any(|s| s.1.record.held != [0; 3]);
                },
            );
            assert_eq!(differs, None, "{lights} lights, border {border}");
            assert!(held, "{lights} lights, border {border}: nothing was held");
        }
    }
}

/// The pile of `order_free_cost` with heavy bodies sliding into it along
/// the floor from both sides.
fn pile_with_rams(count: usize, half: i32) -> (MixedScene, SphereParams) {
    let mut scene = mixed_pile(count, [-half, 0, -half], [half, half], 1);
    let mut key = count as u64 + 10;
    for z in (-half / 2..half / 2).step_by(9_000) {
        for (x, speed) in [(-half - 6_000, 300), (half + 6_000, -300)] {
            scene
                .balls
                .push(Ball::new(key, [x, 3_750, z], 7_500, 5_000).moving([speed, 0, 0]));
            key += 1;
        }
    }
    (scene, boxed(half + 12_000, half))
}

/// The peak of mechanical energy (with what the records may give) as a
/// share of the start, the most held and the fastest body.
fn pile_peak(count: usize, half: i32, ticks: usize, account: &str) -> (f64, f64, f64) {
    let (scene, params) = pile_with_rams(count, half);
    let mut run = MixedRun::new(scene, params, config(account));
    let start = ledger(&run, 50.);
    let (mut most, mut at, mut held, mut fastest) = (f64::MIN, 0, 0f64, 0f64);
    for tick in 1..=ticks {
        run.tick();
        if tick % 10 == 0 || tick < 400 {
            let now = ledger(&run, 50.);
            let all = (now.energy + now.budget) / start.energy;
            if all > most {
                (most, at) = (all, tick);
            }
            held = held.max(now.held.iter().map(|c| c.abs()).sum());
            fastest = fastest.max(now.fastest);
        }
    }
    let end = ledger(&run, 50.);
    println!("PILE {account} {count} bodies, {ticks} ticks: most energy {most:.6} of the start (tick {at}), at the end {:.6}, most held {held:.0}, fastest body {fastest:.0}, awake at the end {}", end.energy / start.energy, run.stats.grains - run.stats.asleep);
    (most, held, fastest)
}

// Mixed sizes and masses falling into a box while heavy bodies ram the
// pile from both sides: mechanical energy (with what the records may give)
// never exceeds the start.
#[test]
fn a_rammed_pile_of_mixed_bodies_never_gains_energy() {
    let (most, held, _) = pile_peak(2_000, 20_000, 1_500, "held");
    assert!(most <= 1.001, "energy {most} of the start");
    assert!(held > 0., "nothing was ever held");
}

// The 20,000 bodies start pressed into each other, and pushing them apart
// lifts them: energy is above the start from tick 1 with any account. So
// the held push is held against the same run without it. The peak (tick 47
// to 50) moves with any detail of the scene: with 19,900 to 20,100 bodies
// it is 2.0101 to 2.0212 of the start without records and 2.0091 to 2.0196
// with them (lower with records in four of the five), and no budget is
// part of it. So the limit is 1% above the run without, not 0.2%.
#[test]
#[ignore = "20,000 bodies for 10,000 ticks, twice"]
fn twenty_thousand_mixed_bodies_for_ten_thousand_ticks() {
    let (most, held, fastest) = pile_peak(20_000, 60_000, 10_000, "held");
    let (without, _, speed) = pile_peak(20_000, 60_000, 10_000, "off");
    assert!(held > 0., "nothing was ever held");
    assert!(
        most <= without * 1.01,
        "energy {most} of the start, {without} without the held push"
    );
    assert!(
        fastest <= speed * 1.05,
        "a body at {fastest}, {speed} without the held push"
    );
}

/// The slow-push figures of the PR for the account `ACCOUNT` names.
#[test]
#[ignore = "measurement"]
fn pusher_removed_while_the_row_moves_on_its_account() {
    for account in ["held", "off"] {
        for lights in [48, 96] {
            for at in [1usize, 2, 3, 4, 5, 6, 8, 12, 20, 40, 80] {
                let mut run = asleep(row(lights, 1000, 300), floor(), config(account));
                let start = exact(&run).0;
                run.ticks(at);
                let truck = 1000.
                    * f64::from(Sand::load(run.state(1).0, run.state(1).1).exact_velocity()[0])
                    / 256.;
                let given = start - truck;
                let mut run = changed(run, |k, s| (k != Key(1)).then_some(s));
                let then = exact(&run).0;
                run.ticks(300);
                let end = exact(&run).0;
                println!("GONE {account} lights {lights} at tick {at}: pusher gave {given:.0}, the rest had {then:.0} ({:+.0}), 300 ticks later {end:.0} ({:+.0})", then - given, end - given);
            }
        }
    }
}

/// Momentum (x, whole units) that the records hold, and its energy budget.
fn held(run: &MixedRun) -> (f64, f64) {
    let states = run.states();
    let x: f64 = states
        .values()
        .map(|s| f64::from(s.1.record.held[0]) / 256.)
        .sum();
    let budget: f64 = states
        .values()
        .map(|s| s.1.record.energy() as f64 / 65_536.)
        .sum();
    (x, budget)
}

#[test]
#[ignore = "trace"]
fn trace_row() {
    let lights: i32 = std::env::var("LIGHTS").map_or(48, |v| v.parse().unwrap());
    let ticks: usize = std::env::var("TICKS").map_or(16, |v| v.parse().unwrap());
    let space = if std::env::var_os("FREE").is_some() {
        empty_space()
    } else {
        floor()
    };
    let mut scene = row(lights, 1000, 300);
    if std::env::var_os("BOTH").is_some() {
        scene.balls.last_mut().unwrap().pos[0] += 100;
        scene.balls.last_mut().unwrap().vel = [-300, 0, 0];
    }
    let mut run = asleep(
        scene,
        space,
        config(&std::env::var("ACCOUNT").unwrap_or("held".into())),
    );
    let rows: Vec<usize> = std::env::var("ROWS").map_or(Vec::new(), |v| {
        v.split(',').map(|t| t.parse().unwrap()).collect()
    });
    let (start, energy) = exact(&run);
    for tick in 1..=ticks {
        run.tick();
        let states = run.states();
        let (p, e) = exact(&run);
        let (h, b) = held(&run);
        let up: Vec<String> = states
            .iter()
            .filter(|(_, s)| s.1.y != 0 || s.1.z != 0 || s.0.y != 0)
            .map(|(k, s)| format!("{}:y{} vy{} vz{}", k.0, s.0.y, s.1.y, s.1.z))
            .collect();
        println!(
            "T{tick} bodies {:+.1} held {h:.1} sum {:+.1} energy {:.6} budget {:.4} {}",
            p - start,
            p + h - start,
            e / energy,
            b / energy,
            up.join(" ")
        );
        let line: Vec<String> = run
            .scene
            .balls
            .iter()
            .map(|b| {
                let v = states[&b.key].1;
                let r = v.record;
                let mark = if r.held[0] != 0 {
                    format!("[{}]", r.held[0] / 256)
                } else {
                    String::new()
                };
                format!(
                    "{}:{}/{}{}{}",
                    v.x,
                    r.behind,
                    r.ahead,
                    mark,
                    if v.rest >= 10 { "z" } else { "" }
                )
            })
            .collect();
        if rows.contains(&tick) {
            println!("   {}", line.join(" "));
        }
    }
}

// A server holds only some of the world. Whether light and heavy bodies
// touch anywhere in what it holds must not decide what a record does: here
// the pusher is gone, only equal bodies are left with its push on the way,
// and the same row must go on the same with and without a light and a heavy
// body touching far away.
#[test]
fn a_held_push_does_not_depend_on_bodies_far_away() {
    let mut handed_on = 0;
    for lights in [48, 96] {
        for at in [2usize, 4, 7, 12] {
            let left = |far: bool| {
                let mut scene = row(lights, 1000, 300);
                if far {
                    scene.balls.push(Ball::new(FAR + 1, [0, 0, 900_000], 2_000, 1));
                    scene.balls.push(Ball::new(FAR + 2, [2_000, 0, 900_000], 2_000, 1000));
                }
                let mut run = asleep(scene, floor(), config("held"));
                run.ticks(at);
                changed(run, |k, s| (k != Key(1) && k != Key(FAR)).then_some(s))
            };
            let (mut alone, mut with) = (left(false), left(true));
            for tick in 1..=80 {
                handed_on += usize::from(held(&alone).0 != 0.);
                alone.tick();
                with.tick();
                let (a, b) = (alone.states(), with.states());
                for (key, state) in &a {
                    assert_eq!(*state, b[key], "{lights} lights, pusher gone at {at}, tick {tick}, body {}", key.0);
                }
            }
        }
    }
    assert!(handed_on > 0, "no push was on its way");
}
