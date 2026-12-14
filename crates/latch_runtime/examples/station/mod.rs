//! The former station, built from boxes and cylinders along the depth axis.
use latch_runtime::{Axis, CharacterSettings, Position, Result, Room, Shape};
pub fn station() -> Result<latch_runtime::Client> {
    let mut room = Room::new(12., 4.5, 12.)?;
    room.lock_axis(Axis::Z);
    room.client.scene.lighting.fog_density = 0.;
    room.client.scene.lighting.sun_direction = [-0.12, 0.15, 1.];
    room.client.scene.lighting.shadows = false;
    let mut z = -3.6;
    macro_rules! panel {
        (($x:expr,$y:expr),($w:expr,$h:expr),$c:expr $(,)?) => {{
            z += 0.012;
            room.place(($x, $y, z), Shape::cuboid(($w, $h, 0.01), $c))
        }};
    }
    macro_rules! disc {
        (($x:expr,$y:expr),$radius:expr,$c:expr $(,)?) => {{
            z += 0.012;
            room.place(
                ($x, $y, z),
                Shape::cylinder($radius, 0.01, $c).rotated(90., 0., 0.),
            )
        }};
    }
    // Sunset behind the observation window.
    panel!((0., 0.), (12., 4.5), 0xd66c86)?;
    panel!((0., 0.58), (12., 1.58), 0xf48a7b)?;
    panel!((0., 0.28), (12., 1.18), 0xffb683)?;
    disc!((-1.2, 1.02), 0.61, 0xffeda5)?;
    for (x, y, w) in [
        (-3.9, 1.4, 1.4),
        (-1.85, 1.13, 0.88),
        (1.54, 1.56, 1.46),
        (3.8, 0.94, 1.17),
    ] {
        panel!((x, y), (w, 0.049), 0xffd19a)?;
        panel!((x + 0.21, y + 0.08), (w * 0.43, 0.039), 0xffd19a)?;
    }
    for (x, y, radius) in [
        (-5.6, -0.6, 1.77),
        (-3.8, -0.8, 1.48),
        (-2.5, -1., 1.54),
        (-0.56, -1., 1.25),
        (1.1, -0.8, 1.58),
        (2.9, -1., 1.37),
        (4.6, -0.94, 1.92),
    ] {
        disc!((x, y), radius, 0xa85c80)?;
    }
    for i in 0..37 {
        let x = -5.95 + f64::from(i) * 0.33;
        let h = f64::from((i * 7) % 11) * 0.053;
        panel!((x, h - 0.61), (0.38, 1.4), 0x51416d)?;
        if i % 3 == 0 {
            panel!((x, h + 0.16), (0.032, 0.28), 0x51416d)?;
            disc!((x, h + 0.3), 0.032, 0xffdf9b)?;
        }
        for j in 0..(i % 3) + 1 {
            panel!(
                (x - 0.08 + f64::from(j) * 0.081, h - 0.016),
                (0.041, 0.06),
                0xffbd86,
            )?;
        }
    }

    // Structural frame, posts and hanging brass fittings.
    let ink = 0x16233f;
    panel!((0., 2.12), (12., 0.28), ink)?;
    panel!((0., 1.96), (12., 0.042), 0x704262)?;
    for x in [-5.88, -3., 0., 3., 5.88] {
        panel!((x, 0.78), (0.12, 2.36), ink)?;
        panel!((x, 1.91), (0.42, 0.18), ink)?;
        panel!((x, 1.8), (0.25, 0.12), ink)?;
    }
    for x in [-4.55, -2.37, 2.37, 4.55] {
        panel!((x, 1.77), (0.028, 0.48), ink)?;
        disc!((x, 1.51), 0.145, ink)?;
        disc!((x, 1.51), 0.105, 0xffd576)?;
    }
    // Raised floor and recessed panels below the walkway.
    panel!((0., -1.285), (12., 1.93), ink)?;
    panel!((0., -0.36), (12., 0.08), 0xffce80)?;
    panel!((0., -0.46), (12., 0.12), 0xcf655c)?;
    panel!((0., -0.60), (12., 0.065), 0x603551)?;
    for i in -6..=6 {
        let x = f64::from(i);
        panel!((x, -1.32), (0.88, 1.02), 0x2a3857)?;
        panel!((x, -1.34), (0.82, 0.92), 0x21304e)?;
        disc!((x, -1.32), 0.29, ink)?;
        disc!((x, -1.32), 0.224, 0x364767)?;
        disc!((x, -1.32), 0.182, ink)?;
        for y in [-1.40, -1.32, -1.24] {
            panel!((x, y), (0.4, 0.024), 0x364767)?;
        }
        panel!((x, -0.45), (0.035, 0.10), 0x7f414e)?;
    }
    for x in [-5.2, 5.2] {
        for (dx, y, radius, colour) in [
            (-0.23, 0.36, 0.25, 0x175263),
            (0.10, 0.56, 0.29, 0x1b6a68),
            (0.28, 0.31, 0.23, 0x26887a),
            (0., 0.22, 0.31, 0x24977b),
        ] {
            disc!((x + dx, y), radius, colour)?;
        }
        panel!((x, -0.09), (0.66, 0.46), 0xb74651)?;
        panel!((x, 0.12), (0.80, 0.14), 0xff9164)?;
    }
    room.platform((0., -0.42, 0.), (12., 0.2, 0.12), 0x294165)?;
    let player = room.controlled_player_at(
        Position::default(),
        CharacterSettings {
            height: 0.64,
            return_below: Some(-3.),
            ..Default::default()
        },
    )?;
    room.client
        .attach(player, (0., 0., 0.), Shape::sphere(0.32, 0x60f4cb))?;
    for (x, y, depth, r, c) in [
        (0., 0.045, 0.29, 0.218, 0x14314a),
        (-0.078, 0.065, 0.36, 0.036, 0xfff4c5),
        (0.078, 0.065, 0.36, 0.036, 0xfff4c5),
        (0., 0.385, 0., 0.057, 0xffce58),
    ] {
        room.client.attach(
            player,
            (x, y, depth),
            Shape::cylinder(r, 0.07, c).rotated(90., 0., 0.),
        )?;
    }
    Ok(room.client)
}
