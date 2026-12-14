//! Sky Orchard. The player and the orchard keeper use the same motor.
use latch_runtime::{
    ai, CharacterSettings, Client, Jump, Key, LevelBox, Locomotion, Position, Result, Room,
    Shape as S, Timeline,
};

pub const TICKS: usize = 1000;
type Point = (f64, f64, f64);
const LEAF: u32 = 0x69db84;
const TEAL: u32 = 0x167f83;
const INK: u32 = 0x193455;
const CREAM: u32 = 0xffefc2;
const MANGO: u32 = 0xffad26;
const CORAL: u32 = 0xff5943;

fn runner() -> CharacterSettings {
    CharacterSettings {
        speed: 6.,
        return_below: Some(-5.),
        ..Default::default()
    }
}

pub fn playable() -> Result<(Client, Key)> {
    let mut r = Room::new(64., 20., 18.)?;
    let k = r.controlled_player_at(Position::default(), runner())?;
    Ok((decorate(r.client, k)?, k))
}

fn decorate(mut r: Client, k: Key) -> Result<Client> {
    r.title = "Latch • Sky Orchard".into();
    r.scene.camera.target_height = 0.45;
    r.scene.camera.distance = 8.8;
    garden(&mut r)?;
    let keeper = Key(2);
    r.game
        .spawn(keeper, runner().at(Position::metres(1.1, 0., -1.4)?)?)?;
    character(&mut r, keeper, 0x64e8ca)?;
    r.sources.possess(
        keeper,
        ai(|actor, state| {
            let tick = state.tick_number();
            let target = if tick % 100 < 50 { 210_000 } else { 70_000 };
            let dx = target - state.get::<Position>(actor).unwrap().x;
            let mut goal = Locomotion::walking((dx / 600).clamp(-42, 42) as i8, 0);
            goal.jump = match tick % 100 {
                36 => Jump::TAKE_OFF_AND_SUSTAIN,
                37..=56 => Jump::SUSTAIN,
                _ => Jump::NONE,
            };
            goal
        }),
    );
    character(&mut r, k, MANGO)?;
    Ok(r)
}

/// Closed route in world space. No view input is needed for replay.
pub fn recorded() -> Result<(Client, Key)> {
    let (mut r, player) = playable()?;
    r.sources.possess(player, route());
    Ok((r, player))
}

pub fn route() -> Timeline<Locomotion> {
    let mut route = Timeline::default();
    for tick in 0..TICKS {
        let mut goal = Locomotion::walking(
            match tick {
                60..=82 => 84,
                83..=249 => 85,
                250..=361 => 127, // run up the stairs at 6 m/s
                443..=463 => -127,
                464..=637 => -32, // walk back down at about 1.5 m/s
                638..=960 => -85,
                _ => 0,
            },
            0,
        );
        goal.jump = match tick {
            116 | 161 | 760 | 816 => Jump::TAKE_OFF_AND_SUSTAIN,
            117..=143 | 162..=194 | 761..=788 | 817..=844 => Jump::SUSTAIN,
            _ => Jump::NONE,
        };
        route.set(tick as u64, goal);
    }
    route
}

fn character(client: &mut Client, key: Key, paint: u32) -> Result<()> {
    use latch_runtime::{Figure, Joint::*, Side};
    let mut robot = Figure::default();
    robot.hip_spacing(0.32);
    robot.part(Pelvis, (0., 0.08, 0.), S::capsule(0.29, 0.67, 0x177b9a));
    robot.part(Torso, (0., 0.10, -0.28), S::cuboid((0.48, 0.52, 0.26), INK));
    robot.part(
        Torso,
        (0., 0.12, -0.42),
        S::cuboid((0.31, 0.17, 0.04), MANGO),
    );
    robot.part(Torso, (0., 0.28, 0.), S::cylinder(0.344, 0.14, CORAL));
    robot.part(Head, (0., 0.63, 0.), S::sphere(0.49, paint));
    robot.part(
        Head,
        (0., 0.62, 0.266),
        S::capsule(0.282, 0.84, INK).rotated(0., 0., 90.),
    );
    robot.part(Head, (0., 1.16, 0.), S::cylinder(0.025, 0.2, INK));
    robot.part(Head, (0., 1.28, 0.), S::sphere(0.085, CORAL));
    for (side, sign) in [(Side::Left, 1.), (Side::Right, -1.)] {
        robot.part(
            Head,
            (sign * 0.154, 0.63, 0.544),
            S::capsule(0.043, 0.154, 0xc6fffe),
        );
        robot.part(
            Head,
            (sign * 0.475, 0.62, 0.),
            S::cylinder(0.148, 0.118, CREAM).rotated(0., 0., 90.),
        );
        robot.part(
            Head,
            (sign * 0.54, 0.62, 0.),
            S::cylinder(0.084, 0.025, CORAL).rotated(0., 0., 90.),
        );
        let swing = sign as f32 * 28.;
        robot.part(
            Torso,
            (sign * 0.362, 0.034, 0.),
            S::capsule(0.115, 0.4, CREAM)
                .rotated(0., 0., sign as f32 * 14.)
                .swing(0.18, swing),
        );
        robot.part(
            Torso,
            (sign * 0.398, -0.118, 0.02),
            S::sphere(0.129, INK).swing(0.18, swing),
        );
        robot.part(Thigh(side), (0., 0., 0.), S::capsule(0.096, 0.472, INK));
        robot.part(Shin(side), (0., 0., 0.), S::capsule(0.082, 0.444, INK));
        robot.part(
            Foot(side),
            (0., 0.105, 0.),
            S::capsule(0.105, 0.34, CORAL).rotated(90., 0., 0.),
        );
    }
    client.scene.figure(key, robot).map_err(Into::into)
}

fn island(r: &mut Client, (x, y, z): Point, w: f32, d: f32) -> Result<()> {
    for (dy, h, inset, c) in [
        (-0.115, 0.23, 0., LEAF),
        (-0.29, 0.12, 0.06, 0x36a987),
        (-0.45, 0.2, 0.14, CREAM),
        (-0.845, 0.59, 0.25, TEAL),
        (-1.25, 0.22, 0.6, INK),
    ] {
        r.place((x, y + dy, z), S::cuboid((w - inset, h, d - inset), c))?;
    }
    for side in [-1., 1.] {
        r.place(
            (x + side * w as f64 * 0.31, y - 1.52, z),
            S::cuboid((0.52, 0.52, 0.52), 0x3482a1).rotated(0., 20., 45.),
        )?;
    }
    Ok(())
}

fn fruit_tree(r: &mut Client, (x, y, z): Point, h: f64) -> Result<()> {
    r.place(
        (x, y + h * 0.43, z),
        S::cylinder(0.19, h as f32 * 0.86, 0x995544),
    )?;
    for (dx, dy, dz, radius, c) in [
        (0., 0.87, 0., 0.46, 0x159779),
        (-0.24, 0.95, 0.08, 0.33, 0x2bc481),
        (0.26, 0.92, 0.03, 0.295, 0x50cc64),
        (0., 1.2, 0., 0.355, 0x91dd55),
    ] {
        r.place(
            (x + dx * h, y + dy * h, z + dz * h),
            S::sphere((radius * h) as f32, c),
        )?;
    }
    for (dx, dy, dz) in [
        (-0.25, 0.86, 0.39),
        (0.15, 1.02, 0.43),
        (0.41, 0.91, 0.28),
        (-0.04, 1.23, 0.34),
    ] {
        r.place((x + dx * h, y + dy * h, z + dz * h), S::sphere(0.16, CORAL))?;
    }
    Ok(())
}

fn gem(r: &mut Client, (x, y, z): Point) -> Result<()> {
    r.place(
        (x, y, z),
        S::cuboid((0.41, 0.41, 0.41), 0xff8617).rotated(32., 22., 45.),
    )?;
    r.place(
        (x, y + 0.055, z),
        S::cuboid((0.39, 0.39, 0.39), 0xffe344).rotated(32., 22., 45.),
    )
}

fn windmill(r: &mut Client, (x, y, z): Point) -> Result<()> {
    r.place((x, y + 1.45, z), S::cylinder(0.91, 2.9, CREAM))?;
    r.place((x, y + 2.97, z), S::cylinder(1.08, 0.26, CORAL))?;
    r.place((x, y + 3.12, z), S::sphere(0.88, CORAL))?;
    for i in 0..4 {
        let a = (if x < 0. { 44. } else { 22. } + 90. * i as f32).to_radians();
        let p = (
            x - 1.12 * a.sin() as f64,
            y + 2.87 + 1.12 * a.cos() as f64,
            z + 1.14,
        );
        r.place(
            p,
            S::cuboid((0.18, 2.28, 0.14), INK).rotated(0., 0., a.to_degrees()),
        )?;
        r.place(
            (
                p.0 - 0.28 * a.sin() as f64,
                p.1 + 0.28 * a.cos() as f64,
                p.2 + 0.1,
            ),
            S::cuboid((0.51, 1.45, 0.08), CREAM).rotated(0., 0., a.to_degrees()),
        )?;
    }
    r.place((x, y + 2.87, z + 1.35), S::sphere(0.32, MANGO))
}

fn garden(r: &mut Client) -> Result<()> {
    for (id, x, w, top) in [
        (10, 1., 4., -0.9),
        (11, 6.425, 1.85, -0.9),
        (12, 11., 4., -0.9),
        (13, 17.5, 1., 0.1),
        (14, 23., 4., 0.85),
    ] {
        island(r, (x, top, 0.), w as f32, 5.)?;
        r.game
            .spawn_box(Key(id), LevelBox::metres([x, top - 0.6, 0.], [w, 1.2, 5.])?)?;
    }
    // The start gate also marks the end of the return journey.
    block(r, 15, [-0.57, -0.56, 0.], [0.5, 0.68, 1.2], TEAL)?;
    let angle = 0.25f64.atan();
    let centre = [15. + angle.sin() * 0.15, -0.4 - angle.cos() * 0.15, 0.];
    let length = 4. / angle.cos();
    r.game.spawn_box(
        Key(16),
        LevelBox::metres(centre, [length, 0.3, 5.])?.rotated([0., 0., angle.to_degrees()])?,
    )?;
    r.place(
        (centre[0], centre[1], 0.),
        S::cuboid((length as f32, 0.3, 5.), CREAM).rotated(0., 0., angle.to_degrees() as f32),
    )?;
    for i in 0..5 {
        let height = 0.75 + 0.15 * i as f64;
        block(
            r,
            20 + i,
            [18.3 + i as f64 * 0.6, height / 2. - 0.5, 0.],
            [0.6, height, 5.],
            if i % 2 == 0 { MANGO } else { CREAM },
        )?;
    }
    block(r, 30, [22.5, 3.18, -0.8], [1.6, 0.36, 3.2], CORAL)?;
    for (id, x) in [(31, 21.99), (32, 23.01)] {
        block(r, id, [x, 1.925, -2.1], [0.48, 2.15, 0.48], INK)?;
    }
    for (x, y, z) in [(4.35, 0.7, 0.), (8.1, 0.7, 0.), (24., 1.58, 0.)] {
        gem(r, (x, y, z))?;
    }
    for (x, y, z) in [
        (-3., 1., -10.),
        (6., -1., -10.),
        (16., 0., -9.),
        (26., 2., -10.),
    ] {
        island(r, (x, y, z), 6., 5.)?;
        windmill(r, (x, y, z))?;
        fruit_tree(r, (x - 2., y, z + 1.), 2.)?;
    }
    for (x, y) in [(0., -0.9), (11., -0.9), (24., 0.85)] {
        fruit_tree(r, (x, y, -2.), 1.9)?;
    }
    // Distant rock spires and banks of clouds around the entire route.
    for i in 0..42 {
        let a = std::f64::consts::TAU * i as f64 / 42.;
        let d = 31. + (i * 7 % 13) as f64;
        let (x, z) = (a.sin() * d, a.cos() * d);
        let h = (i * 13 % 9) as f64 - 6.;
        r.place(
            (x, h - 10., z),
            S::capsule(2.6, 20., if i % 2 == 0 { 0x659dc3 } else { 0x77babb }),
        )?;
        if i % 3 == 0 {
            for j in -2..=2 {
                let offset = j as f64 * 1.65;
                r.place(
                    (
                        x * 0.79 + offset * a.cos(),
                        h + 4.,
                        z * 0.79 - offset * a.sin(),
                    ),
                    S::sphere(2.3 - 0.32 * (j * j) as f32, 0xfffbef),
                )?;
            }
        }
    }
    Ok(())
}

fn block(
    r: &mut Client,
    id: u64,
    [x, y, z]: [f64; 3],
    [w, h, d]: [f64; 3],
    colour: u32,
) -> Result<()> {
    r.game
        .spawn_box(Key(id), LevelBox::metres([x, y, z], [w, h, d])?)?;
    r.place((x, y, z), S::cuboid((w as f32, h as f32, d as f32), colour))
}

#[test]
fn same_orchard_from_public_parts() -> Result<()> {
    use latch_core::scheduler::{Schedule, Simulation};
    use latch_runtime::{Client, Game, Position, Scene};
    let (mut preset, player) = recorded()?;
    let schedule = Schedule::build(vec![
        latch_core::character::return_after_fall(),
        latch_core::character::controller(),
        latch_core::level::movement(),
    ])?;
    let mut game = Game::from_simulation(Simulation::new(schedule, 0));
    game.spawn(player, runner().at(Position::default())?)?;
    let mut scene = Scene::new(64., 20., 18.)?;
    scene.follow(player);
    let mut built = decorate(Client::new(game, scene), player)?;
    built.sources.possess(player, route());
    for id in 0..TICKS {
        for client in [&mut built, &mut preset] {
            client.advance(std::time::Duration::from_millis(16), |_, _| {})?;
        }
        assert_eq!(
            built.game.simulation().state_hash(),
            preset.game.simulation().state_hash(),
            "tick {id}"
        );
    }
    Ok(())
}

#[test]
fn robot_faces_travel_and_plants_both_feet_on_the_return_trip() -> Result<()> {
    let (mut client, player) = recorded()?;
    let mut planted = [false; 2];
    for tick in 0..630 {
        client.advance(std::time::Duration::from_millis(16), |_, _| {})?;
        let pose = client.scene.walking_pose(player, 1.).unwrap();
        if tick == 318 {
            assert!(pose.forward.x > 0.99);
        }
        if (490..620).contains(&tick) {
            assert!(pose.forward.x < -0.99);
            for (index, leg) in pose.legs.iter().enumerate() {
                if leg.planted && (18.0..21.0).contains(&leg.foot.x) {
                    let tread = ((leg.foot.x - 18.) / 0.6).floor();
                    assert!((leg.foot.y - (0.25 + tread * 0.15)).abs() < 0.001);
                    planted[index] = true;
                }
            }
        }
    }
    assert_eq!(planted, [true, true]);
    Ok(())
}
