use latch_core::{
    character::*,
    scheduler::{Schedule, Simulation},
    Game, Key, LevelBox, Position, Velocity,
};
type Result = std::result::Result<(), Box<dyn std::error::Error>>;
const HERO: Key = Key(1);
fn floor(g: &mut Game, id: u64, left: f64, right: f64, top: f64) {
    g.spawn_box(
        Key(id),
        LevelBox::metres(
            [(left + right) / 2., top - 0.1, 0.],
            [right - left, 0.2, 4.],
        )
        .unwrap(),
    )
    .unwrap();
}
fn tick(g: &mut Game, x: i8, jump: Jump) -> i32 {
    g.input(
        HERO,
        Locomotion {
            move_x: x,
            move_z: 0,
            jump,
        },
    );
    g.step().unwrap();
    pos(g).y
}
fn pos(g: &Game) -> Position {
    g.get(HERO).unwrap()
}
fn velocity(g: &Game) -> Velocity {
    g.get(HERO).unwrap()
}
fn state(g: &Game) -> JumpState {
    g.get(HERO).unwrap()
}
fn start(y: f64) -> Game {
    let mut g = Game::new();
    floor(&mut g, 0, -10., 1., 0.);
    g.spawn_character(HERO, Position::metres(0., y, 0.).unwrap())
        .unwrap();
    g
}
#[test]
fn leave_an_actual_ledge_and_jump_on_the_last_grace_tick() {
    for delay in [5, 6] {
        let mut g = start(0.9);
        tick(&mut g, 0, Jump::NONE);
        assert!(g.ground(HERO).is_some());
        for _ in 0..40 {
            tick(&mut g, 127, Jump::NONE);
            if g.ground(HERO).is_none() {
                break;
            }
        }
        assert!(pos(&g).x > 100000 && g.ground(HERO).is_none());
        assert!(!g.get::<latch_core::Body>(HERO).unwrap().is_supported());
        assert_eq!(state(&g).grace_left, 6);
        for _ in 0..delay {
            tick(&mut g, 127, Jump::NONE);
        }
        tick(&mut g, 127, Jump::TAKE_OFF_AND_SUSTAIN);
        assert_eq!(velocity(&g).y > 0, delay == 5);
        assert_eq!(state(&g).grace_left, 0);
    }
}
#[test]
fn buffer_boundary_and_coincident_requests() {
    let mut drop = start(2.5);
    while drop.ground(HERO).is_none() {
        tick(&mut drop, 0, Jump::NONE);
        assert!(drop.next_tick() < 60);
    }
    for (early, again) in [(8, false), (9, false), (8, true)] {
        let mut g = start(2.5);
        for t in 0..drop.next_tick() {
            tick(
                &mut g,
                0,
                if t + early == drop.next_tick() {
                    Jump::TAKE_OFF
                } else {
                    Jump::NONE
                },
            );
        }
        assert!(g.ground(HERO).is_some());
        tick(
            &mut g,
            0,
            if again {
                Jump::TAKE_OFF_AND_SUSTAIN
            } else {
                Jump::SUSTAIN
            },
        );
        assert_eq!(velocity(&g).y > 0, early == 8);
        assert_eq!(state(&g).buffer_left, 0);
        for _ in 0..80 {
            tick(&mut g, 0, Jump::SUSTAIN);
        }
        assert_eq!(pos(&g).y, 90000);
    }
}
#[test]
fn height_apex_and_held_request_never_repeats() {
    for (held, peak, apex) in [(true, 150150, 25), (false, 36036, 12)] {
        let mut g = start(0.9);
        for _ in 0..60 {
            tick(&mut g, 0, Jump::NONE);
        }
        let mut best = (0, 0);
        for t in 1..=120 {
            let y = tick(
                &mut g,
                0,
                if held {
                    Jump::TAKE_OFF_AND_SUSTAIN
                } else if t == 1 {
                    Jump::TAKE_OFF
                } else {
                    Jump::NONE
                },
            );
            if y > best.0 {
                best = (y, t);
            }
            if t > 52 {
                assert_eq!(y, 90000);
            }
        }
        assert_eq!(best, (90000 + peak, apex));
    }
}
#[test]
fn ceiling_stops_ascent_and_terminal_speed_cannot_skip_a_thin_floor() -> Result {
    let mut g = start(0.9);
    floor(&mut g, 2, -1., 1., 2.4);
    tick(&mut g, 0, Jump::NONE);
    tick(&mut g, 0, Jump::TAKE_OFF_AND_SUSTAIN);
    for _ in 0..5 {
        tick(&mut g, 0, Jump::SUSTAIN);
        assert!(pos(&g).y <= 130001);
    }
    assert!(velocity(&g).y < 0);
    let mut g = Game::new();
    g.spawn_box(
        Key(0),
        LevelBox::metres([0., -0.001, 0.], [10., 0.002, 4.])?,
    )?;
    g.spawn_character(HERO, Position::metres(0., 30., 0.)?)?;
    let mut fastest = 0;
    for _ in 0..160 {
        tick(&mut g, 0, Jump::NONE);
        fastest = fastest.min(velocity(&g).y);
    }
    assert_eq!(fastest, -38400);
    assert_eq!(pos(&g).y, 90000);
    Ok(())
}
#[test]
fn ramps_and_steps_keep_support_in_both_directions() -> Result {
    for steps in [0, 5, 13] {
        let mut g = Game::new();
        floor(&mut g, 0, -10., 0., 0.);
        if steps > 0 {
            let width = 4. / steps as f64;
            for i in 0..steps {
                let x = i as f64 * width;
                floor(&mut g, i + 3, x, x + width, (i + 1) as f64 / steps as f64);
            }
        } else {
            let a = 0.25f64.atan();
            g.spawn_box(
                Key(3),
                LevelBox::metres(
                    [2. + a.sin() * 0.1, 0.5 - a.cos() * 0.1, 0.],
                    [4. / a.cos(), 0.2, 4.],
                )?
                .rotated([0., 0., a.to_degrees()])?,
            )?;
        }
        floor(&mut g, 2, 4., 14., 1.);
        g.spawn_character(HERO, Position::metres(-1., 0.9, 0.)?)?;
        tick(&mut g, 0, Jump::NONE);
        for dir in [127, -127] {
            for t in 0..if dir > 0 { 120 } else { 145 } {
                let previous = pos(&g);
                tick(&mut g, dir, Jump::NONE);
                // A steep rounded lip can be supported by step assist without a walkable normal.
                assert_eq!(
                    velocity(&g).y,
                    0,
                    "steps {steps} tick {t} {dir} {:?}",
                    pos(&g)
                );
                assert!((pos(&g).y - previous.y) * i32::from(dir.signum()) >= 0);
                assert!(g.get::<latch_core::Body>(HERO).unwrap().is_supported());
                assert_eq!(state(&g).grace_left, 6);
                if steps != 5 {
                    assert!(
                        g.ground(HERO).is_some(),
                        "steps {steps}, dir {dir}, tick {t}, {:?}",
                        pos(&g)
                    );
                }
            }
            assert_eq!(pos(&g).y, if dir > 0 { 190000 } else { 90000 });
        }
    }
    Ok(())
}
#[test]
fn replace_controller_with_a_double_jump() -> Result {
    let double_jump = controller_with(|motor, goal, grounded, state, velocity| {
        motor.drive(goal, grounded, state, velocity, 1);
    });
    let schedule = Schedule::build(vec![double_jump, latch_core::level::movement()])?;
    let mut g = Game::from_simulation(Simulation::new(schedule, 0));
    floor(&mut g, 0, -5., 5., 0.);
    g.spawn_character(HERO, Position::metres(0., 0.9, 0.)?)?;
    tick(&mut g, 0, Jump::NONE);
    for n in 0..3 {
        tick(&mut g, 0, Jump::TAKE_OFF_AND_SUSTAIN);
        assert_eq!(velocity(&g).y == 11550, n < 2);
        tick(&mut g, 0, Jump::SUSTAIN);
    }
    Ok(())
}

#[test]
fn a_missed_platform_returns_the_actor_without_a_pending_jump() -> Result {
    let mut g = Game::new();
    floor(&mut g, 0, -2., 1., 0.);
    let spawn = Position::metres(0., 0.9, 0.)?;
    let settings = CharacterSettings {
        return_below: Some(-2.),
        ..Default::default()
    };
    g.spawn(HERO, settings.at(spawn)?)?;
    for _ in 0..100 {
        tick(&mut g, 127, Jump::NONE);
        if pos(&g).y < -160000 {
            break;
        }
    }
    assert!(pos(&g).y < -160000);
    tick(&mut g, 0, Jump::TAKE_OFF);
    assert!(state(&g).buffer_left > 0);
    for _ in 0..8 {
        tick(&mut g, 0, Jump::NONE);
    }
    assert_eq!(pos(&g), spawn);
    assert_eq!(velocity(&g), Velocity::default());
    Ok(())
}

#[test]
fn authored_arc_and_air_control_are_per_actor() -> Result {
    let mut g = Game::new();
    floor(&mut g, 0, -5., 5., 0.);
    let settings = CharacterSettings {
        jump_height: 1.,
        time_to_apex: 0.32,
        air_acceleration: 0.,
        air_braking: 0.,
        ..Default::default()
    };
    g.spawn(HERO, settings.at(Position::metres(0., 0.9, 0.)?)?)?;
    tick(&mut g, 0, Jump::NONE);
    tick(&mut g, 127, Jump::NONE);
    let initial = velocity(&g).x;
    assert!(initial > 0 && initial < 6400);
    tick(&mut g, 127, Jump::TAKE_OFF_AND_SUSTAIN);
    let launch = velocity(&g).x;
    assert!(launch > initial);
    for t in 2..=20 {
        tick(&mut g, if t < 10 { -127 } else { 0 }, Jump::SUSTAIN);
        assert_eq!(velocity(&g).x, launch);
        assert!(velocity(&g).y > 0);
    }
    assert!((pos(&g).y - 190000).abs() < 100);
    tick(&mut g, 0, Jump::SUSTAIN);
    assert_eq!(velocity(&g).y, 0);
    for _ in 0..30 {
        tick(&mut g, 0, Jump::NONE);
    }
    assert_eq!(velocity(&g), Velocity::default());
    Ok(())
}

#[test]
fn jump_from_every_tick_on_each_flight() -> Result {
    use latch_core::Body;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    for (rise, tread) in [(0.30, 0.20), (0.15, 0.28)] {
        for speed in [1.5, 6.] {
            for down in [false, true] {
                let launches = Arc::new(AtomicUsize::new(0));
                let counter = launches.clone();
                let observe = controller_with(move |motor, goal, supported, state, v| {
                    if motor.drive(goal, supported, state, v, 0) {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                });
                let mut g = Game::from_simulation(Simulation::new(
                    Schedule::build(vec![observe, latch_core::level::movement()])?,
                    0,
                ));
                let length = 10. * tread;
                floor(&mut g, 0, -6., 0., 0.);
                for i in 0..10 {
                    let x = i as f64 * tread;
                    let top = (i + 1) as f64 * rise;
                    g.spawn_box(
                        Key(2 + i),
                        LevelBox::metres([x + tread / 2., top / 2., 0.], [tread, top, 4.])?,
                    )?;
                }
                floor(&mut g, 12, length, length + 6., 10. * rise);
                let (x, y, dir) = if down {
                    (length + 1., 0.9 + 10. * rise, -127)
                } else {
                    (-1., 0.9, 127)
                };
                // No grace or buffer to hide a missed decision.
                let settings = CharacterSettings {
                    speed,
                    coyote_time: 0.,
                    jump_buffer: 0.,
                    ..Default::default()
                };
                g.spawn(HERO, settings.at(Position::metres(x, y, 0.)?)?)?;
                tick(&mut g, 0, Jump::NONE);
                let mut edges = 0;
                let mut presses = 0;
                loop {
                    let p = pos(&g);
                    let body = g.get::<Body>(HERO).unwrap();
                    assert!(
                        body.is_supported(),
                        "{rise}/{tread} speed {speed} down {down} {p:?}"
                    );
                    edges += usize::from(body.ground().is_none());
                    let save = g.simulation().save();
                    tick(&mut g, dir, Jump::TAKE_OFF_AND_SUSTAIN);
                    let launch = velocity(&g).y;
                    assert!(
                        launch > 0 && pos(&g).y > p.y,
                        "{rise}/{tread} speed {speed} down {down} {p:?} {launch}"
                    );
                    assert_eq!(state(&g).buffer_left, 0);
                    assert_eq!(state(&g).grace_left, 0);
                    tick(&mut g, dir, Jump::TAKE_OFF_AND_SUSTAIN);
                    // A tread can redirect horizontal speed upward. Count actual takeoffs.
                    assert_eq!(launches.swap(0, Ordering::Relaxed), 1);
                    g.restore(&save)?;
                    tick(&mut g, dir, Jump::NONE);
                    presses += 1;
                    assert!(presses < 220);
                    let x = f64::from(pos(&g).x) / 100000.;
                    let finished = if down { x < -0.65 } else { x > length + 0.65 };
                    if finished {
                        break;
                    }
                }
                assert!(edges > 0);
                println!(
                    "{rise}/{tread} speed {speed} down {down}: {presses} presses, {edges} on edges"
                );
            }
        }
    }
    Ok(())
}

// The default arc starts at 26 gravity steps. A game writes velocity before
// the motor, then the level sweep subtracts one step on each airborne tick.
const GRAVITY: i32 = 462;
const PAD: i32 = 2 * 26 * GRAVITY;

fn check_launch(g: &mut Game, speed: i32, button: impl Fn(i32) -> Jump) -> Result {
    g.input(HERO, Velocity::new(0, speed, 0));
    let run = |g: &mut Game, range: std::ops::RangeInclusive<i32>| {
        range
            .map(|t| {
                let y = pos(g).y;
                tick(g, 0, button(t));
                let expected = speed - t * GRAVITY;
                assert_eq!(velocity(g).y, expected, "tick {t}");
                assert_eq!(pos(g).y - y, expected);
                assert_eq!(state(g).grace_left, 0);
                g.simulation().state_hash()
            })
            .collect::<Vec<_>>()
    };
    let ticks = speed / GRAVITY;
    run(g, 1..=ticks / 3);
    let save = g.simulation().save();
    let hashes = run(g, ticks / 3 + 1..=ticks);
    g.restore(&save)?;
    assert_eq!(run(g, ticks / 3 + 1..=ticks), hashes);
    Ok(())
}

#[test]
fn pads_keep_their_speed_with_or_without_jump_and_do_not_grant_grace() -> Result {
    for release in [0, 1, 26, 53] {
        let mut g = start(0.9);
        tick(&mut g, 0, Jump::NONE);
        check_launch(&mut g, PAD, |t| match t {
            1 if release == 1 => Jump::TAKE_OFF,
            1 if release > 1 => Jump::TAKE_OFF_AND_SUSTAIN,
            _ if t <= release => Jump::SUSTAIN,
            _ => Jump::NONE,
        })?;
    }
    let mut g = start(0.9);
    tick(&mut g, 0, Jump::NONE);
    check_launch(&mut g, PAD, |t| {
        if t == 4 {
            Jump::TAKE_OFF
        } else {
            Jump::NONE
        }
    })
}

#[test]
fn knockback_before_and_after_release_and_stomp_on_descent() -> Result {
    for (age, release) in [(4, 6), (4, 4), (6, 2), (30, 28)] {
        let mut g = start(0.9);
        tick(&mut g, 0, Jump::NONE);
        tick(&mut g, 0, Jump::TAKE_OFF_AND_SUSTAIN);
        for t in 1..age {
            tick(
                &mut g,
                0,
                if t < release {
                    Jump::SUSTAIN
                } else {
                    Jump::NONE
                },
            );
        }
        assert_eq!(velocity(&g).y < 0, age == 30);
        check_launch(&mut g, 20 * GRAVITY, |t| {
            if age + t - 1 < release {
                Jump::SUSTAIN
            } else {
                Jump::NONE
            }
        })?;
    }
    Ok(())
}

#[test]
fn launch_from_an_assisted_stair_edge() -> Result {
    let mut g = start(0.9);
    floor(&mut g, 2, 1., 4., 0.30);
    for _ in 0..30 {
        tick(&mut g, 127, Jump::NONE);
        if g.ground(HERO).is_none() && g.get::<latch_core::Body>(HERO).unwrap().is_supported() {
            return check_launch(&mut g, PAD, |_| Jump::NONE);
        }
    }
    panic!("never reached the assisted edge")
}

#[test]
fn a_buffered_tap_is_a_short_hop() -> Result {
    let mut g = start(1.);
    tick(&mut g, 0, Jump::TAKE_OFF);
    for _ in 0..6 {
        tick(&mut g, 0, Jump::NONE);
    }
    assert!(g.ground(HERO).is_some());
    assert!(state(&g).buffer_left > 0);
    let peak = (0..30).map(|_| tick(&mut g, 0, Jump::NONE)).max().unwrap();
    assert_eq!(peak - 90000, 36036);
    Ok(())
}

#[test]
fn deliberate_dive_still_respects_the_fall_limit() {
    let mut g = start(10.);
    g.input(HERO, Velocity::metres_per_second(0., -50., 0.).unwrap());
    tick(&mut g, 0, Jump::NONE);
    assert_eq!(velocity(&g).y, -38400);
}
