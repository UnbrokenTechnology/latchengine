use latch_core::{
    character::{Jump, JumpState, Locomotion, Motor},
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, Game, Key, LevelBox, Position, Velocity,
};

fn character() -> (Body, Motor) {
    let mut game = Game::new();
    let key = Key(1);
    game.spawn_character(key, Position::metres(0., 0.9, 0.).unwrap())
        .unwrap();
    (game.get(key).unwrap(), game.get(key).unwrap())
}

// A fresh motor state rules out a jump borrowed from coyote time.
fn can_jump(scene: &Scene, motor: Motor, body: Body, position: Position) -> bool {
    let mut speed = Velocity::default();
    let launched = motor.drive(
        Locomotion {
            jump: Jump::TAKE_OFF_AND_SUSTAIN,
            ..Default::default()
        },
        body.is_supported(),
        &mut JumpState::default(),
        &mut speed,
        0,
    );
    let result = scene.advance(position, speed, body);
    launched && result.velocity.y > 0 && !result.body.is_supported()
}

fn landing(scene: &Scene, body: Body, target: Position, arrival: i32, approach: i32) -> bool {
    // End the falling sweep on the rim, then release input. Measure gravity
    // from the default character instead of duplicating the motor tuning.
    let gravity = scene
        .advance(
            Position {
                y: target.y + 200000,
                ..target
            },
            Velocity::default(),
            body,
        )
        .velocity
        .y;
    let start = Position {
        x: target.x + approach,
        y: target.y + arrival,
        ..target
    };
    let hit = scene.advance(start, Velocity::new(-approach, -arrival - gravity, 0), body);
    if !hit.body.is_supported() || hit.velocity.y != 0 {
        return false;
    }
    let mut still = hit;
    for _ in 0..120 {
        still = scene.advance(still.position, Velocity::default(), still.body);
        if !still.body.is_supported() || still.position != hit.position {
            return false;
        }
    }
    still.body.asleep()
}

#[test]
fn platform_edges() {
    let (body, motor) = character();
    let mut missed = Vec::new();
    println!("edge shape height cm rest leave_tick land3 land6 approach3 approach6 jump along turn sleep");
    for height in [1., 3.] {
        for (name, width, depth, corner) in [
            ("straight", 4., 4., false),
            ("corner", 4., 4., true),
            ("beam3", 0.03, 4., false),
            ("beam5", 0.05, 4., false),
            ("beam10", 0.1, 4., false),
            ("beam20", 0.2, 4., false),
            ("post", 0.1, 0.1, false),
            ("wall", 0.02, 4., false),
        ] {
            let shape = LevelBox::metres(
                [
                    -width / 2.,
                    height / 2.,
                    if corner { -depth / 2. } else { 0. },
                ],
                [width, height, depth],
            )
            .unwrap();
            let world = Index::new([Solid::new(0, shape)]);
            let scene = Scene::new(&world);
            for cm in -1..=32 {
                // The extra sample is on the centreline of a narrow support.
                let offset = if cm < 0 {
                    -width / 2.
                } else {
                    f64::from(cm) / 100.
                };
                let outward = if corner {
                    offset / 2_f64.sqrt()
                } else {
                    offset
                };
                let mut start =
                    Position::metres(outward, height + 0.58, if corner { outward } else { 0. })
                        .unwrap();
                let distance_squared =
                    f64::from(start.x.max(0)).powi(2) + f64::from(start.z.max(0)).powi(2);
                start.y += (32000_f64.powi(2) - distance_squared)
                    .max(0.)
                    .sqrt()
                    .round() as i32;
                let mut rest = scene.advance(start, Velocity::default(), body);
                let first = rest;
                let mut leave = 0;
                let mut drift = false;
                for tick in 1..=120 {
                    if tick > 1 {
                        rest = scene.advance(rest.position, rest.velocity, rest.body);
                    }
                    drift |= rest.position != start;
                    if !rest.body.is_supported() && leave == 0 {
                        leave = tick;
                    }
                }
                let outcome = if rest.position.y < start.y - 32000 {
                    "falls"
                } else if drift {
                    "slides"
                } else {
                    "stays"
                };
                let jump = can_jump(&scene, motor, first.body, first.position);
                let turn = can_jump(&scene, motor, rest.body, rest.position);
                let mut along = true;
                let mut walk = first;
                for _ in 0..20 {
                    // Move parallel to the edge, from the corner towards
                    // the straight face. Reverse to stay on the short post.
                    let travel = if walk.position.z <= -2000 && depth < 1. {
                        2000
                    } else {
                        -2000
                    };
                    walk = scene.advance(walk.position, Velocity::new(0, 0, travel), walk.body);
                    along &= can_jump(&scene, motor, walk.body, walk.position);
                }
                let [land3, land6, approach3, approach6] =
                    [(4800, 0), (9600, 0), (9600, 4800), (9600, 9600)]
                        .map(|(fall, across)| landing(&scene, body, start, fall, across));
                let sleep = rest.body.asleep();
                println!("edge {name} {height} {cm} {outcome} {leave} {land3} {land6} {approach3} {approach6} {jump} {along} {turn} {sleep}");
                let expected = width >= 0.05 && cm <= 22;
                if jump != expected
                    || turn != expected
                    || land3 != expected
                    || land6 != expected
                    || expected
                        && (leave != 0 || drift || !sleep || !along || !approach3 || !approach6)
                {
                    missed.push((name, height, cm));
                }
            }
        }
    }
    assert!(
        missed.is_empty(),
        "{} failures, first {:?}",
        missed.len(),
        missed.first()
    );
}

#[test]
fn walk_off_starts_one_grace_window() {
    let (body, motor) = character();
    let shape = LevelBox::metres([-2., -0.5, 0.], [4., 1., 4.]).unwrap();
    let world = Index::new([Solid::new(1, shape)]);
    let scene = Scene::new(&world);
    for step in [100, 1600, 4800, 6400, 9600] {
        let mut motion = scene.advance(
            Position::metres(-0.01, 0.9, 0.).unwrap(),
            Velocity::default(),
            body,
        );
        let mut state = JumpState::default();
        let mut free_ticks = 0;
        for _ in 0..300 {
            let supported = motion.body.is_supported();
            motor.drive(
                Locomotion::walking(127, 0),
                supported,
                &mut state,
                &mut motion.velocity,
                0,
            );
            motion.velocity.x = step;
            motion = scene.advance(motion.position, motion.velocity, motion.body);
            if motion.body.is_supported() {
                assert_eq!(free_ticks, 0);
            } else {
                assert!(
                    motion.position.x > 22627,
                    "step {step} at {:?}",
                    motion.position
                );
                assert_eq!(state.grace_left, 6u16.saturating_sub(free_ticks));
                free_ticks += 1;
                if free_ticks == 12 {
                    break;
                }
            }
        }
        assert_eq!(free_ticks, 12);
    }
}
