//! Static level contacts for Game. A body moves against the level independently
//! of other movers. For interactions between grains see crate::collision.
mod geometry;
mod index;
mod motion;
mod system;

use crate::{
    ecs::EntityBuilder,
    scheduler::SimError,
    units::{UnitError, UNITS_PER_METRE},
    Game, Key, Position, Velocity,
};
use glam::{DQuat, DVec3, EulerRot};
pub use system::movement;

const SCALE: f64 = UNITS_PER_METRE as f64;
const SPHERE: i32 = 0;
const CAPSULE: i32 = 1;
// A rounded foot can take several ticks to get over a riser.
const CLIMBING: i32 = 2;
const SLEEP_TICKS: i32 = 30;
const NORMAL: f64 = 1_000_000_000.0;

#[derive(Debug, thiserror::Error)]
pub enum LevelError {
    #[error(transparent)]
    Units(#[from] UnitError),
    #[error("dimensions must be positive, and capsule height must include both caps")]
    Dimensions,
    #[error("expected a finite rotation, slope in [0, 90) degrees, nonnegative step height or representable gravity")]
    Setting,
}

/// Centre and full dimensions in metres. Orientation is stored once for replay.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelBox {
    center: Position,
    size: Position,
    rotation: [i32; 4],
}
crate::define_component!(LevelBox, "latch.LevelBox");

impl LevelBox {
    pub fn metres(
        [x, y, z]: [f64; 3],
        [width, height, depth]: [f64; 3],
    ) -> Result<Self, LevelError> {
        let size = Position::metres(width, height, depth)?;
        if size.x <= 0 || size.y <= 0 || size.z <= 0 {
            return Err(LevelError::Dimensions);
        }
        Ok(Self {
            center: Position::metres(x, y, z)?,
            size,
            rotation: [0, 0, 0, NORMAL as i32],
        })
    }
    /// Set orientation in degrees. Rotate about world X, then Y, then Z.
    pub fn rotated(mut self, [x, y, z]: [f64; 3]) -> Result<Self, LevelError> {
        if ![x, y, z].iter().all(|a| a.is_finite()) {
            return Err(LevelError::Setting);
        }
        let q = DQuat::from_euler(
            EulerRot::ZYX,
            z.to_radians(),
            y.to_radians(),
            x.to_radians(),
        );
        self.rotation = q.to_array().map(|a| (a * NORMAL).round() as i32);
        Ok(self)
    }
}

/// Support at the end of the last completed tick. Positive Y is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    pub body: Key,
    pub normal: [f64; 3],
}

/// Upright collider and its contact state. Pair with Position (the centre)
/// and Velocity. All fields are integer component data, including sleep.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Body {
    support: Key,
    normal: [i32; 3],
    radius: i32,
    half_segment: i32,
    gravity: i32,
    step: i32,
    slope: i32,
    rest: i32,
    kind: i32,
}
crate::define_component!(Body, "latch.Body");

impl Body {
    /// Radius in metres. Positive Y is up. Gravity defaults to −9.81 m/s².
    pub fn sphere(radius: f64) -> Result<Self, LevelError> {
        let radius = Position::metres(radius, 0., 0.)?.x;
        if radius <= 0 {
            return Err(LevelError::Dimensions);
        }
        Self {
            support: Key(0),
            normal: [0; 3],
            radius,
            half_segment: 0,
            gravity: 0,
            step: 0,
            slope: 0,
            rest: 0,
            kind: SPHERE,
        }
        .with_gravity(-9.81)?
        .with_slope_limit(45.)
    }
    /// Radius and total height in metres, including the rounded ends.
    pub fn capsule(radius: f64, height: f64) -> Result<Self, LevelError> {
        let mut b = Self::sphere(radius)?;
        let half_height = Position::metres(height, 0., 0.)?.x / 2;
        if half_height < b.radius {
            return Err(LevelError::Dimensions);
        }
        b.half_segment = half_height - b.radius;
        b.kind = CAPSULE;
        b.with_step_height(0.3)
    }
    /// Signed acceleration along Y in metres per second squared. Zero disables it.
    pub fn with_gravity(mut self, acceleration: f64) -> Result<Self, LevelError> {
        let units = acceleration * SCALE * crate::time::TICK_DURATION.as_secs_f64().powi(2);
        if !(i32::MIN as f64..=i32::MAX as f64).contains(&units) {
            return Err(LevelError::Setting);
        }
        self.gravity = units.round() as i32;
        self.rest = 0;
        Ok(self)
    }
    /// Maximum assisted step in metres for a capsule. Zero disables assistance.
    pub fn with_step_height(mut self, metres: f64) -> Result<Self, LevelError> {
        if metres < 0. {
            return Err(LevelError::Setting);
        }
        self.step = Position::metres(0., metres, 0.)?.y;
        Ok(self)
    }
    /// Steepest ground in degrees from horizontal. Defaults to 45 degrees.
    pub fn with_slope_limit(mut self, degrees: f64) -> Result<Self, LevelError> {
        if !(0.0..90.).contains(&degrees) {
            return Err(LevelError::Setting);
        }
        self.rest = 0;
        self.slope = (degrees.to_radians().cos() * NORMAL).round().max(1.) as i32;
        Ok(self)
    }
    pub fn ground(self) -> Option<Ground> {
        (self.normal != [0; 3]).then(|| Ground {
            body: self.support,
            normal: self.normal.map(|a| a as f64 / NORMAL),
        })
    }
    pub fn asleep(self) -> bool {
        self.rest >= SLEEP_TICKS
    }
}

impl Game {
    /// Add an immovable solid to the default level. Its key identifies the support.
    pub fn spawn_box(&mut self, key: Key, shape: LevelBox) -> Result<(), SimError> {
        self.spawn(key, EntityBuilder::new().with(shape))
    }
    /// Start a sphere or upright capsule at its centre, initially at rest.
    pub fn spawn_body(&mut self, key: Key, center: Position, body: Body) -> Result<(), SimError> {
        self.spawn(
            key,
            EntityBuilder::new()
                .with(center)
                .with(Velocity::default())
                .with(body),
        )
    }
    /// Last completed tick’s walkable support, if any.
    pub fn ground(&self, key: Key) -> Option<Ground> {
        self.get::<Body>(key)?.ground()
    }
}

fn point(p: Position) -> DVec3 {
    DVec3::new(p.x as f64, p.y as f64, p.z as f64)
}
