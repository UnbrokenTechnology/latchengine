//! The same 1,000 ticks as the original moving-player recording.
//! All the artwork lives in the view, including the player's face.
use latch_runtime::{Key, Position, Result, Room, Shape, Velocity};

pub const PLAYER: Key = Key(1);
pub const TICKS: usize = 1000;

pub fn room() -> Result<Room> {
    let mut room = Room::new(12.0, 4.5)?;
    station(&mut room)?;
    let right = Velocity::metres_per_second(2.5, 0., 0.)?;
    let left = Velocity::metres_per_second(-2.5, 0., 0.)?;
    let player = room.player(right, 0x60f4cb)?;
    for (tick, velocity) in [
        (100, left),
        (300, right),
        (500, left),
        (700, right),
        (900, left),
    ] {
        room.game.inputs_at(tick)?.set(player, velocity);
    }
    // Stop at the centre after the recording, keeping the player in view.
    room.game
        .inputs_at(TICKS as u64)?
        .set(player, Velocity::default());
    face(&mut room, player)?;
    Ok(room)
}

#[allow(dead_code)] // The offscreen example uses only the recording.
pub fn playable() -> Result<Room> {
    let mut room = Room::new(12., 4.5)?;
    station(&mut room)?;
    let player = room.walking_player(0x60f4cb)?;
    face(&mut room, player)?;
    Ok(room)
}

fn face(room: &mut Room, player: Key) -> Result<()> {
    for (x, y, radius, colour) in [
        (0., 0.045, 0.218, 0x14314a),
        (-0.078, 0.065, 0.036, 0xfff4c5),
        (0.078, 0.065, 0.036, 0xfff4c5),
        (0., 0.385, 0.057, 0xffce58),
    ] {
        room.scene.attach(
            player,
            Position::metres(x, y, 0.)?,
            Shape::Circle { radius, colour },
        )?;
    }
    Ok(())
}

fn station(r: &mut Room) -> Result<()> {
    // Sunset behind the observation window.
    r.rectangle((0., 0.), (12., 4.5), 0xd66c86)?;
    r.rectangle((0., 0.58), (12., 1.58), 0xf48a7b)?;
    r.rectangle((0., 0.28), (12., 1.18), 0xffb683)?;
    r.circle((-1.2, 1.02), 0.61, 0xffeda5)?;
    for (x, y, w) in [
        (-3.9, 1.4, 1.4),
        (-1.85, 1.13, 0.88),
        (1.54, 1.56, 1.46),
        (3.8, 0.94, 1.17),
    ] {
        r.rectangle((x, y), (w, 0.049), 0xffd19a)?;
        r.rectangle((x + 0.21, y + 0.08), (w * 0.43, 0.039), 0xffd19a)?;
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
        r.circle((x, y), radius, 0xa85c80)?;
    }
    for i in 0..37 {
        let x = -5.95 + f64::from(i) * 0.33;
        let h = f64::from((i * 7) % 11) * 0.053;
        r.rectangle((x, h - 0.61), (0.38, 1.4), 0x51416d)?;
        if i % 3 == 0 {
            r.rectangle((x, h + 0.16), (0.032, 0.28), 0x51416d)?;
            r.circle((x, h + 0.3), 0.032, 0xffdf9b)?;
        }
        for j in 0..(i % 3) + 1 {
            r.rectangle(
                (x - 0.08 + f64::from(j) * 0.081, h - 0.016),
                (0.041, 0.06),
                0xffbd86,
            )?;
        }
    }

    // Structural frame, posts and hanging brass fittings.
    let ink = 0x16233f;
    r.rectangle((0., 2.12), (12., 0.28), ink)?;
    r.rectangle((0., 1.96), (12., 0.042), 0x704262)?;
    for x in [-5.88, -3., 0., 3., 5.88] {
        r.rectangle((x, 0.78), (0.12, 2.36), ink)?;
        r.rectangle((x, 1.91), (0.42, 0.18), ink)?;
        r.rectangle((x, 1.8), (0.25, 0.12), ink)?;
    }
    for x in [-4.55, -2.37, 2.37, 4.55] {
        r.rectangle((x, 1.77), (0.028, 0.48), ink)?;
        r.circle((x, 1.51), 0.145, ink)?;
        r.circle((x, 1.51), 0.105, 0xffd576)?;
    }
    // Raised floor and recessed panels below the walkway.
    r.rectangle((0., -1.285), (12., 1.93), ink)?;
    r.rectangle((0., -0.36), (12., 0.08), 0xffce80)?;
    r.rectangle((0., -0.46), (12., 0.12), 0xcf655c)?;
    r.rectangle((0., -0.60), (12., 0.065), 0x603551)?;
    for i in -6..=6 {
        let x = f64::from(i);
        r.rectangle((x, -1.32), (0.88, 1.02), 0x2a3857)?;
        r.rectangle((x, -1.34), (0.82, 0.92), 0x21304e)?;
        r.circle((x, -1.32), 0.29, ink)?;
        r.circle((x, -1.32), 0.224, 0x364767)?;
        r.circle((x, -1.32), 0.182, ink)?;
        for y in [-1.40, -1.32, -1.24] {
            r.rectangle((x, y), (0.4, 0.024), 0x364767)?;
        }
        r.rectangle((x, -0.45), (0.035, 0.10), 0x7f414e)?;
    }
    for x in [-5.2, 5.2] {
        for (dx, y, radius, colour) in [
            (-0.23, 0.36, 0.25, 0x175263),
            (0.10, 0.56, 0.29, 0x1b6a68),
            (0.28, 0.31, 0.23, 0x26887a),
            (0., 0.22, 0.31, 0x24977b),
        ] {
            r.circle((x + dx, y), radius, colour)?;
        }
        r.rectangle((x, -0.09), (0.66, 0.46), 0xb74651)?;
        r.rectangle((x, 0.12), (0.80, 0.14), 0xff9164)?;
    }
    Ok(())
}
