//! The standard locomotion vocabulary and a replaceable flat motor.
use crate::intents::{Intent, WireIntent};
use latch_core::{
    ecs::EntityBuilder,
    scheduler::{Schedule, ScheduleError, Simulation, System},
    units::UnitError,
    Game, Position, Velocity,
};

pub use latch_core::character::{Jump, Locomotion};
impl Intent for Locomotion {}
impl WireIntent for Locomotion {
    fn decode(bytes: &[u8]) -> Option<Self> {
        Locomotion::decode(bytes)
    }
}

/// Per-character settings converted to simulation units once.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Walker {
    speed: i32,
    radius: i32,
}
latch_core::define_component!(Walker, "latch.Walker");
impl Default for Walker {
    fn default() -> Self {
        Self::new(2.5, 0.32).expect("valid walker defaults")
    }
}
impl Walker {
    pub fn new(metres_per_second: f64, radius_metres: f64) -> Result<Self, WalkerError> {
        if metres_per_second < 0. || radius_metres <= 0. {
            return Err(WalkerError::Size);
        }
        let radius = Position::metres(radius_metres, 0., 0.)?.x;
        if radius == 0 {
            return Err(WalkerError::Size);
        }
        Ok(Self {
            speed: Velocity::metres_per_second(metres_per_second, 0., 0.)?.x,
            radius,
        })
    }
    pub fn radius(self) -> i32 {
        self.radius
    }
    pub fn at(self, p: Position) -> EntityBuilder {
        EntityBuilder::new()
            .with(p)
            .with(self)
            .with(Locomotion::default())
    }
    /// Motor seam. A solid level can sweep this displacement instead of clamping it.
    pub fn desired_motion(self, input: Locomotion) -> Velocity {
        input.at_speed(self.speed)
    }
}
#[derive(thiserror::Error, Debug)]
pub enum WalkerError {
    #[error(transparent)]
    Units(#[from] UnitError),
    #[error("speed must be nonnegative and radius at least one simulation unit after rounding")]
    Size,
    #[error(transparent)]
    Schedule(#[from] ScheduleError),
    #[error("room width and depth must be positive")]
    Bounds,
}
pub fn flat_motor(width: f64, depth: f64) -> Result<System, WalkerError> {
    let half = Position::metres(width * 0.5, 0., depth * 0.5)?;
    if half.x <= 0 || half.z <= 0 {
        return Err(WalkerError::Bounds);
    }
    Ok(System::new("walk")
        .reads::<Locomotion>()
        .reads::<Walker>()
        .writes::<Position>()
        .each(move |rows| {
            for ((p, &input), &walker) in rows
                .write::<Position>()?
                .iter_mut()
                .zip(rows.read::<Locomotion>()?)
                .zip(rows.read::<Walker>()?)
            {
                let v = walker.desired_motion(input);
                let move_axis = |p: i32, d, extent: i32| {
                    let limit = (extent - walker.radius).max(0);
                    p.saturating_add(d).clamp(-limit, limit)
                };
                p.x = move_axis(p.x, v.x, half.x);
                p.z = move_axis(p.z, v.z, half.z);
            }
            Ok(())
        }))
}
pub fn walking_game(width: f64, depth: f64) -> Result<Game, WalkerError> {
    let schedule = Schedule::build(vec![
        latch_core::game::movement(),
        flat_motor(width, depth)?,
    ])?;
    Ok(Game::from_simulation(Simulation::new(schedule, 0)))
}

#[test]
fn every_recorded_direction_respects_the_speed_limit() {
    let walker = Walker::default();
    for x in i8::MIN..=i8::MAX {
        for z in i8::MIN..=i8::MAX {
            let v = walker.desired_motion(Locomotion::walking(x, z));
            assert!(v.x * v.x + v.z * v.z <= 4000 * 4000);
        }
    }
    assert_eq!(
        walker.desired_motion(Locomotion::walking(127, 0)),
        Velocity::new(4000, 0, 0)
    );
}
