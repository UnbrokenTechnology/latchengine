//! Static level contacts. A body moves against the level independently
//! of other movers. For interactions between grains see crate::collision.
mod footing;
pub mod geometry;
pub mod index;
pub mod motion;
pub mod report;

pub use crate::level_system::movement;
use crate::{
    fine::{Fine3, FINE_BITS},
    units::{UnitError, UNITS_PER_METRE},
    Position,
};
use glam::DQuat;

const SCALE: f64 = UNITS_PER_METRE as f64;
const SPHERE: i16 = 0;
const CAPSULE: i16 = 1;
// A rounded foot can take several ticks to move around a tread edge.
const ON_STEP_EDGE: i16 = 2;
const UNSUPPORTED: i16 = 3;
const SLEEP_TICKS: i16 = 30;
/// Length of a stored normal or rotation.
pub const NORMAL: i32 = 1_000_000_000;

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
crate::define_component!(
    LevelBox {
        center,
        size,
        rotation
    },
    "latch.LevelBox"
);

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
            rotation: [0, 0, 0, NORMAL],
        })
    }
    /// Centre and side lengths (above zero) in stored units, not turned.
    pub(crate) fn upright(center: Position, [x, y, z]: [i32; 3]) -> Self {
        Self { center, size: Position { x, y, z }, rotation: [0, 0, 0, NORMAL] }
    }
    /// Centre, side lengths and rotation (x, y, z, w) as stored.
    pub(crate) fn parts(&self) -> ([i32; 3], [i32; 3], [i32; 4]) {
        let whole = |p: Position| [p.x, p.y, p.z];
        (whole(self.center), whole(self.size), self.rotation)
    }
    /// The centre, and how far the box reaches from it at most along x, y
    /// and z (more than it does if the box is rotated).
    pub fn extent(&self) -> (Position, [i32; 3]) {
        let half = [self.size.x, self.size.y, self.size.z].map(|side| side / 2 + 1);
        let reach = if self.rotation == [0, 0, 0, NORMAL] {
            half
        } else {
            // Longer than half the diagonal, whatever the angle.
            [half.iter()
                .fold(0i32, |sum, &side| sum.saturating_add(side)); 3]
        };
        (self.center, reach)
    }
    /// Set orientation in degrees. Rotate about world X, then Y, then Z.
    pub fn rotated(mut self, [x, y, z]: [f64; 3]) -> Result<Self, LevelError> {
        if ![x, y, z].iter().all(|a| a.is_finite()) {
            return Err(LevelError::Setting);
        }
        let half = |degrees: f64| crate::math::sin_cos_degrees(degrees / 2.);
        let ((sx, cx), (sy, cy), (sz, cz)) = (half(x), half(y), half(z));
        let q = DQuat::from_xyzw(0., 0., sz, cz)
            * DQuat::from_xyzw(0., sy, 0., cy)
            * DQuat::from_xyzw(sx, 0., 0., cx);
        self.rotation = q.to_array().map(|a| (a * f64::from(NORMAL)).round() as i32);
        Ok(self)
    }
}

/// Support at the end of the last completed tick. Positive Y is up, and the
/// normal is in [`NORMAL`]ths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ground<Id = u64> {
    pub body: Id,
    pub normal: [i32; 3],
}

/// Upright collider and its contact state. Pair with Position (the centre)
/// and Velocity. All fields are integer component data, including sleep.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Body {
    support: u64,
    tread: u64,
    obstacle: u64,
    obstacle_normal: [i32; 3],
    normal: [i32; 3],
    radius: i32,
    half_segment: i32,
    gravity: i32,
    step: i32,
    slope: i32,
    rest: i16,
    kind: i16,
}
crate::define_component!(
    Body {
        support,
        tread,
        obstacle,
        obstacle_normal,
        normal,
        radius,
        half_segment,
        gravity,
        step,
        slope,
        rest,
        kind
    },
    "latch.Body"
);

impl Body {
    /// Radius in metres. Positive Y is up. Gravity defaults to −9.81 m/s².
    pub fn sphere(radius: f64) -> Result<Self, LevelError> {
        let radius = Position::metres(radius, 0., 0.)?.x;
        if radius <= 0 {
            return Err(LevelError::Dimensions);
        }
        Self {
            support: 0,
            tread: 0,
            obstacle: 0,
            obstacle_normal: [0; 3],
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
        let tick = crate::time::TICK_DURATION.as_secs_f64();
        let units = acceleration * SCALE * (tick * tick);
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
        self.slope = (crate::math::sin_cos_degrees(degrees).1 * f64::from(NORMAL)).round().max(1.) as i32;
        Ok(self)
    }
    /// May the character stand, turn, sleep or take off here?
    pub fn is_supported(self) -> bool {
        self.kind == ON_STEP_EDGE || (self.kind != UNSUPPORTED && self.normal != [0; 3])
    }
    /// The load-bearing surface, including the paving behind a kerb.
    pub fn tread(self) -> Option<u64> {
        self.is_supported().then_some(self.tread)
    }
    /// Physical contact passing the normal test, independent of walking support.
    pub fn ground(self) -> Option<Ground> {
        (self.normal != [0; 3]).then(|| Ground {
            body: self.support,
            normal: self.normal,
        })
    }
    /// First blocking contact of the tick, preferring an obstacle over a floor.
    /// Cleared each tick. Use ground for continued support.
    pub fn hit(self) -> Option<motion::Hit> {
        (self.obstacle_normal != [0; 3]).then(|| motion::Hit {
            body: self.obstacle,
            normal: self.obstacle_normal,
        })
    }
    /// In stored units: radius and half the straight part.
    pub(crate) fn collider(&self) -> (i32, i32) {
        (self.radius, self.half_segment)
    }
    pub fn asleep(self) -> bool {
        self.rest >= SLEEP_TICKS
    }
}

fn point(p: Position) -> Fine3 {
    [p.x, p.y, p.z].map(|c| i64::from(c) << FINE_BITS)
}
