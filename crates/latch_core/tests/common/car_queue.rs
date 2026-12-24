//! 40 cars, 39 of them nose to tail and pushed from behind by the last one.
//!
//! A car is a body 4 m across (the engine has only spheres); a tick is
//! 1/62.5 s. All cars weigh the same.

use super::sand_scene::{Pos, Vel};
use super::server_pair::Scene;
use latch_core::collision::{BoxWalls, SleepParams, SphereParams};
use latch_core::scheduler::{Key, TickInputs};

pub const CARS: usize = 40;
/// 4 m in engine units of 10 µm.
pub const CAR: i32 = 400_000;
/// 20 m/s: the fastest the velocity type allows is 20.5 m/s.
pub const RAM_SPEED: i16 = 32_000;
/// Where the road ends on both sides, as limits on car centres.
pub const ROAD: i32 = 104 * 100_000;

/// Start position of car `n`. Car 0 is the one that rams the others; it
/// starts 8 m behind car 1.
pub fn start_x(n: usize) -> i32 {
    let in_queue = -80 * 100_000 + n as i32 * CAR;
    if n == 0 { in_queue - 2 * CAR } else { in_queue }
}

pub fn cars() -> Scene {
    (0..CARS)
        .map(|n| {
            let speed = if n == 0 { RAM_SPEED } else { 0 };
            (Key(n as u64), Pos { x: start_x(n), y: CAR / 2, z: 0 }, Vel { x: speed, ..Vel::ZERO })
        })
        .collect()
}

/// Between car 19 and car 20: 20 cars on each server.
pub const MIDDLE: i32 = -80 * 100_000 + 19 * CAR + CAR / 2;

/// No sleeping (a sleeping body does not budge when hit), and cars that
/// touch lose 1% of their speed per tick.
pub fn car_params() -> SphereParams {
    SphereParams {
        diameter: CAR,
        walls: BoxWalls { min: [-ROAD, CAR / 2, 0], max: [ROAD, i32::MAX, 0] },
        gravity: [0, -251, 0],
        contact_margin: CAR / 4,
        linear_damping: latch_core::Fraction::new(0.99),
        tangent_friction: latch_core::Fraction::new(0.2),
        sleep: SleepParams::OFF,
    }
}

/// The rear car keeps its engine on this long.
pub const PUSH_TICKS: u64 = 350;

/// What the drivers do: the rear car drives at full speed into the queue and
/// keeps pushing until `PUSH_TICKS`. From then on, every 50 ticks, some
/// driver hits the gas for a moment, forward or back.
pub fn driver_inputs(tick: u64) -> TickInputs {
    let mut inputs = TickInputs::new();
    let mut drive = |car: u64, speed: i16| inputs.set(Key(car), Vel { x: speed, ..Vel::ZERO });
    if tick < PUSH_TICKS {
        drive(0, RAM_SPEED);
    } else if tick % 50 == 0 {
        let n = tick / 50;
        drive(n * 17 % CARS as u64, if n % 2 == 0 { RAM_SPEED } else { -RAM_SPEED });
    }
    inputs
}
