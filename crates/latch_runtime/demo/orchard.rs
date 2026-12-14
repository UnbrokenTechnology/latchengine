//! Sky Orchard. Only the central terrace is walkable. All scenery is visual.
use latch_runtime::{Client, Key, Locomotion, Result, Room, Shape as S, Timeline};

pub const TICKS: usize = 1000;
type Point = (f64, f64, f64);
const LEAF: u32 = 0x69db84;
const TEAL: u32 = 0x167f83;
const INK: u32 = 0x193455;
const CREAM: u32 = 0xffefc2;
const MANGO: u32 = 0xffad26;
const CORAL: u32 = 0xff5943;

pub fn playable() -> Result<(Client, Key)> {
    let mut r = Room::new(10., 8., 8.)?;
    let k = r.controlled_player()?;
    Ok((decorate(r.client, k)?, k))
}

fn decorate(mut r: Client, k: Key) -> Result<Client> {
    r.title = "Latch • Sky Orchard".into();
    garden(&mut r)?;
    r.scene.face_motion(k);
    character(&mut r, k)?;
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
        let (x, z) = match tick % 500 {
            0..=34 | 435..=499 => (0, 0),
            35..=84 => (127, 0),
            85..=134 => (0, -127),
            135..=234 => (-127, 0),
            235..=334 => (0, 127),
            335..=384 => (127, 0),
            _ => (0, -127),
        };
        route.set(tick as u64, Locomotion::walking(x, z));
    }
    route
}

fn character(r: &mut Client, k: Key) -> Result<()> {
    let mut part = |p, s| r.attach(k, p, s);
    part((0., 0.57, 0.), S::capsule(0.31, 0.77, 0x177b9a))?;
    part((0., 0.63, -0.28), S::cuboid((0.48, 0.52, 0.26), INK))?;
    part((0., 0.65, -0.42), S::cuboid((0.31, 0.17, 0.04), MANGO))?;
    part((0., 0.81, 0.), S::cylinder(0.344, 0.14, CORAL))?;
    part((0., 1.16, 0.), S::sphere(0.49, MANGO))?;
    part(
        (0., 1.15, 0.266),
        S::capsule(0.282, 0.84, INK).rotated(0., 0., 90.),
    )?;
    for s in [-1., 1.] {
        part((s * 0.154, 1.16, 0.544), S::capsule(0.043, 0.154, 0xc6fffe))?;
        part(
            (s * 0.475, 1.15, 0.),
            S::cylinder(0.148, 0.118, CREAM).rotated(0., 0., 90.),
        )?;
        part(
            (s * 0.54, 1.15, 0.),
            S::cylinder(0.084, 0.025, CORAL).rotated(0., 0., 90.),
        )?;
        part(
            (s * 0.362, 0.564, 0.),
            S::capsule(0.115, 0.4, CREAM)
                .rotated(0., 0., s as f32 * 14.)
                .swing(0.71, s as f32 * 28.),
        )?;
        part(
            (s * 0.398, 0.412, 0.02),
            S::sphere(0.129, INK).swing(0.71, s as f32 * 28.),
        )?;
        part(
            (s * 0.165, 0.236, 0.),
            S::capsule(0.106, 0.31, INK).swing(0.39, -s as f32 * 38.),
        )?;
        part(
            (s * 0.176, 0.122, 0.047),
            S::capsule(0.125, 0.414, CORAL)
                .rotated(90., 0., 0.)
                .swing(0.39, -s as f32 * 38.),
        )?;
    }
    part((0., 1.69, 0.), S::cylinder(0.025, 0.2, INK))?;
    part((0., 1.81, 0.), S::sphere(0.085, CORAL))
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
    island(r, (0., 0., 0.), 10., 8.)?;
    for (x, y, z, w, d) in [
        (-2.22, 0.55, -6.55, 3.45, 3.),
        (2.4, 1.22, -9., 3.6, 3.4),
        (-0.6, 1.94, -12.4, 3.7, 3.1),
        (-5.2, 2.05, -15.5, 6., 5.),
        (7.8, 0.45, -7., 4., 5.),
        (-8., -0.6, -5., 4., 4.),
        (7.8, 1.2, 2., 3., 3.),
        (-8., 0.25, 3., 3., 3.),
        (1.5, 0.3, 8., 5., 4.),
        (-5., 1.6, 11., 4., 4.),
    ] {
        island(r, (x, y, z), w, d)?;
        if w < 4. {
            gem(r, (x, y + 0.81, z))?;
        }
    }
    windmill(r, (-5.4, 2.05, -16.))?;
    windmill(r, (8., 0.45, -8.2))?;
    for (x, y, z, h) in [
        (-4., 0., -2.7, 2.45),
        (4.1, 0., -2.6, 1.95),
        (-8., -0.6, -5., 3.),
        (-3.2, 2.05, -16., 1.9),
        (0., 0.3, 8.5, 2.45),
        (-5., 1.6, 11., 2.8),
    ] {
        fruit_tree(r, (x, y, z), h)?;
    }
    for i in 0..5 {
        let t = i as f64;
        r.place(
            (4.74 + t * 0.82, -0.33 + t * 0.24, -5.3),
            S::cuboid((0.88, 0.28, 1.72), if i % 2 == 0 { MANGO } else { CREAM }),
        )?;
    }
    for i in -3..=3 {
        for j in -3..=3 {
            if i * i + j * j > 10 {
                continue;
            }
            let (x, z) = (i as f64 * 0.96, j as f64 * 0.96);
            r.place(
                (x, 0., z),
                S::cuboid(
                    (0.928, 0.025, 0.928),
                    if (i + j) % 2 == 0 { 0xffdf96 } else { 0xffe8ad },
                ),
            )?;
        }
    }
    for (x, z) in [(-2.98, -1.28), (-2.42, -2.25), (-1.86, -3.22)] {
        gem(r, (x, 0.62, z))?;
    }
    for i in 0..46 {
        let s = if i % 2 == 0 { -1. } else { 1. };
        let x = s * (3.32 + (i * 29 % 13) as f64 * 0.116);
        let z = (i * 19 % 47) as f64 * 0.155 - 3.6;
        let a = (i % 4) as f32 * 0.048;
        r.place(
            (x, 0.07, z),
            S::sphere(0.14 + a, if i % 3 == 0 { 0x20a775 } else { 0x98df3d }),
        )?;
        if i % 3 == 0 {
            r.place(
                (x, 0.27 + a as f64, z),
                S::sphere(0.113, if i % 2 == 0 { 0xff6362 } else { 0xfff2ce }),
            )?;
        }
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

#[test]
fn same_orchard_from_public_parts() -> Result<()> {
    use latch_core::scheduler::{Schedule, Simulation};
    use latch_runtime::{flat_motor, Client, Game, Position, Scene, Walker};
    let (mut preset, player) = recorded()?;
    let schedule = Schedule::build(vec![latch_core::game::movement(), flat_motor(10., 8.)?])?;
    let mut game = Game::from_simulation(Simulation::new(schedule, 0));
    game.spawn(player, Walker::default().at(Position::default()))?;
    let mut scene = Scene::new(10., 8., 8.)?;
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
