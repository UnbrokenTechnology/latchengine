use latch_core::{
    character::{Jump, JumpState, Locomotion, Motor},
    level::{
        geometry::Solid,
        index::Index,
        motion::{Motion, Scene},
    },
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
fn can_jump(scene: &Scene, motor: Motor, movement: Motion) -> bool {
    let Motion {
        body,
        position,
        velocity: mut speed,
    } = movement;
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
    // End the falling sweep on the rim, then request rest. Measure gravity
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
    println!("edge shape height cm rest unsupported_tick detached_tick land3 land6 approach3 approach6 jump along turn sleep");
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
            let surface = Solid::new(0, shape);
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
                let mut detached = 0;
                let mut drift = false;
                for tick in 1..=120 {
                    if tick > 1 {
                        rest = scene.advance(rest.position, rest.velocity, rest.body);
                    }
                    drift |= rest.position != start;
                    let centre = glam::DVec3::new(
                        f64::from(rest.position.x),
                        f64::from(rest.position.y),
                        f64::from(rest.position.z),
                    );
                    if detached == 0 && surface.contact(centre, 58000., 32000.).gap > 1. {
                        detached = tick;
                    }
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
                let jump = can_jump(&scene, motor, first);
                let turn = can_jump(&scene, motor, rest);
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
                    along &= can_jump(&scene, motor, walk);
                }
                let [land3, land6, approach3, approach6] =
                    [(4800, 0), (9600, 0), (9600, 4800), (9600, 9600)]
                        .map(|(fall, across)| landing(&scene, body, start, fall, across));
                let sleep = rest.body.asleep();
                println!("edge {name} {height} {cm} {outcome} {leave} {detached} {land3} {land6} {approach3} {approach6} {jump} {along} {turn} {sleep}");
                let expected = width >= 0.05 && cm <= 22;
                if jump != expected
                    || turn != expected
                    || approach3 != expected
                    || approach6 != expected
                    || land3 != expected
                    || land6 != expected
                    || expected && (leave != 0 || detached != 0 || drift || !sleep || !along)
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

#[test]
fn descending_from_a_perch_measures_drop_from_the_top() {
    let (body, _) = character();
    let rim = LevelBox::metres([-1., -0.5, 0.], [2., 1., 2.]).unwrap();
    // Start 22.5 cm over the rim, already below the level of the top.
    // One 6 m/s tick takes the foot just clear of the original platform.
    let start = Position::metres(
        0.225,
        0.58 + (0.32_f64.powi(2) - 0.225_f64.powi(2)).sqrt(),
        0.,
    )
    .unwrap();
    for (drop, expected) in [(0.3, true), (0.30001, false), (0.31, false)] {
        let floor = LevelBox::metres([1., -drop - 0.5, 0.], [2., 1., 2.]).unwrap();
        let world = Index::new([Solid::new(1, rim), Solid::new(2, floor)]);
        let moved = Scene::new(&world).advance(start, Velocity::new(9600, 0, 0), body);
        assert_eq!(
            moved.body.is_supported(),
            expected,
            "drop {drop}, {moved:?}"
        );
    }
}

#[test]
fn fragmented_tread_uses_the_same_evidence_across_copies() {
    let upper = LevelBox::metres([1., 0.1, 0.], [2., 0.2, 2.]).unwrap();
    let pieces = (0..2500)
        .map(|part| {
            let center = -f64::from(2 * part + 1) / 100_000.;
            let tile = LevelBox::metres([center, -0.01, 0.], [0.00002, 0.02, 2.]).unwrap();
            (part as u64 + 1, tile)
        })
        .collect::<Vec<_>>();
    let build = |parity: Option<u64>, missing| {
        let mut solids = vec![Solid::new(0, upper)];
        solids.extend(
            pieces
                .iter()
                .filter(|(id, _)| *id != missing && parity.is_none_or(|bit| id % 2 == bit))
                .map(|&(id, tile)| Solid::new(id, tile)),
        );
        Index::new(solids)
    };
    let full = build(None, 0);
    let local = build(Some(0), 0);
    let remote = Index::new(
        pieces
            .iter()
            .rev()
            .filter(|(id, _)| id % 2 == 1)
            .map(|&(id, tile)| Solid::new(id, tile)),
    );
    let gap = build(None, 1250);
    let body = Body::capsule(0.3, 1.8).unwrap();
    let start = Position::metres(-0.31, 0.9, 0.).unwrap();
    let base = LevelBox::metres([-1.025, -0.01, 0.], [1.95, 0.02, 2.]).unwrap();
    let approach = Index::new([Solid::new(0, upper), Solid::new(9999, base)]);
    let step = Scene::new(&approach).advance(start, Velocity::new(5000, 0, 0), body);
    // Establish the steep contact on a complete floor before replacing it.
    let floor = Index::new([
        Solid::new(0, upper),
        Solid::new(
            9999,
            LevelBox::metres([-1., -0.01, 0.], [2., 0.02, 2.]).unwrap(),
        ),
    ]);
    let edge = Scene::new(&floor).advance(start, Velocity::new(5000, 0, 0), body);
    assert_ne!(step.position, edge.position);
    let hold = |scene: Scene| scene.advance(edge.position, Velocity::default(), edge.body);
    let expected = hold(Scene::new(&full));
    assert!(expected.body.is_supported() && expected.ground().is_none());
    assert_eq!(hold(Scene::new(&local).with_copies(&remote)), expected);
    assert!(!hold(Scene::new(&gap)).body.is_supported());
}
