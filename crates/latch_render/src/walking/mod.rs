//! Client-side walking in metres. Feed one accepted sample per simulation
//! tick, then interpolate as often as needed. No simulation writes.
mod legs;
mod terrain;
use glam::DVec3 as V;
use latch_core::time::TICK_DURATION;
pub(crate) use legs::{Fit, TURN_RATE};
pub use legs::{Leg, Pose};
pub(crate) use terrain::make_room;
pub use terrain::{Flight, Terrain};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Travel {
    Supported,
    /// No ground reading on a rounded edge. Require geometry as evidence.
    Uncertain,
    Air,
    Warp,
    Correction,
}

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Contact { foot: usize, point: V },
    MissedPlant { foot: usize },
    Landed,
}

#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    offset: f64,
    speed: f64,
}
impl Spring {
    fn decay(&mut self, w: f64) -> f64 {
        let t = TICK_DURATION.as_secs_f64();
        let j = self.speed + w * self.offset;
        let e = (-w * t).exp();
        self.offset = (self.offset + j * t) * e;
        self.speed = (self.speed - w * j * t) * e;
        self.offset
    }
}

/// Heights here refer to the bottom of the character. Add an eye or centre
/// offset after interpolation. The eye never inherits gait or pelvis motion.
#[derive(Clone, Copy, Default, Debug)]
pub struct Frame {
    pub eye_base: V,
    pub body_base: V,
    pub pose: Option<Pose>,
    pub airborne: bool,
}

impl Frame {
    fn interpolate(self, next: Self, alpha: f64) -> Self {
        let t = alpha.clamp(0., 1.);
        Self {
            eye_base: self.eye_base.lerp(next.eye_base, t),
            body_base: self.body_base.lerp(next.body_base, t),
            pose: self.pose.zip(next.pose).map(|(a, b)| a.interpolate(b, t)),
            airborne: if t < 1. { self.airborne } else { next.airborne },
        }
    }
}

/// Persistent presentation for one actor. The default is a plain shape.
#[derive(Default)]
pub struct Walker {
    /// Disable the weight shift and synthetic contacts for a plain shape.
    pub still: bool,
    legs: Option<legs::Gait>,
    last: Option<V>,
    line: Option<Flight>,
    spring: Spring,
    body_spring: Spring,
    phase: f64,
    side: usize,
    shift: f64,
    rest_offset: f64,
    previous: Frame,
    current: Frame,
}

impl Walker {
    pub fn with_legs(length: f64) -> Result<Self, crate::scene::InvalidSize> {
        if !length.is_finite() || !(0.01..=100.).contains(&length) {
            return Err(crate::scene::InvalidSize);
        }
        Ok(Self {
            legs: Some(legs::Gait::new(length)),
            ..Self::default()
        })
    }
    pub(crate) fn fit(&mut self, fit: Fit) {
        if let Some(legs) = &mut self.legs {
            legs.fit = fit;
        }
    }
    pub(crate) fn current(&self) -> Frame {
        self.current
    }

    pub fn frame(&self, terrain: &Terrain, alpha: f64) -> Frame {
        let mut frame = self.previous.interpolate(self.current, alpha);
        frame.pose = frame.pose.map(|p| p.clear_swing(terrain));
        frame
    }

    /// Sample the bottom of the physical shape. Send Air explicitly for
    /// takeoff and true falls. Corrected samples never count as gait distance.
    pub fn advance(&mut self, terrain: &Terrain, bottom: V, travel: Travel) -> Option<Event> {
        let first = self.last.is_none();
        let old = self.last.replace(bottom).unwrap_or(bottom);
        let delta = bottom - old;
        let flat = delta.with_y(0.);
        let distance = flat.length();
        let line = terrain.flight(bottom);
        let reset = first
            || travel == Travel::Warp
            || (travel == Travel::Correction && delta.length() > 0.3);
        let correction = travel == Travel::Correction && !reset;
        let airborne = match travel {
            Travel::Air => true,
            Travel::Uncertain => {
                self.current.airborne
                    || (line.is_none()
                        && ![0., 0.15, 0.3, -0.15, -0.3].iter().any(|&d| {
                            let q = bottom + flat.normalize_or_zero() * d;
                            terrain
                                .floor(q, 0.31, 0.31)
                                .is_some_and(|y| (y - bottom.y).abs() <= 0.301)
                        }))
            }
            _ => false,
        };
        let landing = self.current.airborne && !airborne && !reset && !correction;
        let target = if airborne {
            bottom.y
        } else {
            line.map_or(bottom.y, |f| f.height(bottom))
        };
        self.previous = self.current;
        if reset || correction || landing {
            self.phase = 0.;
            self.side = 0;
            self.shift = 0.;
            self.rest_offset = 0.;
            self.spring = Spring::default();
            self.body_spring = Spring::default();
            if correction {
                self.spring.offset = self.current.eye_base.y - target;
                self.body_spring.offset = self.current.body_base.y - target;
            }
        } else if self.current.airborne != airborne || self.line != line {
            // Preserve the vertical arc when stepping off the envelope.
            // Adjacent cells can describe different spans of the same
            // long grade. Only ease the height error at this position.
            let base = match (self.line, line) {
                (Some(previous), Some(_)) if !airborne => previous.height(bottom),
                _ => self.current.eye_base.y - self.spring.offset,
            };
            let change = target - base - if airborne { delta.y } else { 0. };
            self.spring.offset -= change;
            self.body_spring.offset -= change;
        } else if !airborne && line.is_none() && delta.y.abs() > 0.00002 {
            // A tilted single plane is continuous. A kerb changes the
            // supporting plane even if a round foot spends ticks on its lip.
            let slope = |p| {
                terrain
                    .surface(p, 0.32, 0.32)
                    .is_some_and(|(_, n)| n.y < 0.99999)
            };
            let look = flat.normalize_or_zero() * 0.3;
            if !slope(old) && !slope(bottom) && !slope(bottom + look) && !slope(old - look) {
                self.spring.offset -= delta.y;
                self.body_spring.offset -= delta.y;
            }
        }
        self.line = line;
        let eye_base = bottom.with_y(target + self.spring.decay(if airborne { 72. } else { 32. }));
        let mut body_base =
            bottom.with_y(target + self.body_spring.decay(if airborne { 72. } else { 40. }));
        let mut event = landing.then_some(Event::Landed);
        let mut pose = None;
        let restart = reset || correction || landing;
        if let Some(gait) = &mut self.legs {
            let (p, beat) = gait.step(terrain, body_base, flat, line, airborne, restart);
            pose = Some(p);
            if !restart {
                event = beat;
            }
        } else if !self.still && !airborne && !restart && distance > 1e-6 {
            let step = step_length(line, flat, 0.58);
            self.phase += distance / step;
            if self.phase >= 1. {
                self.phase = self.phase.fract();
                self.side ^= 1;
                if let Some(y) = terrain.floor(bottom, 0.04, 0.32) {
                    event = Some(Event::Contact {
                        foot: self.side,
                        point: bottom.with_y(y),
                    });
                }
            }
            self.shift = 0.014 * (std::f64::consts::PI * self.phase).sin().powi(2);
        } else {
            self.shift *= 0.6;
        }
        if self.legs.is_none() {
            // At a stop let the rigid attachment settle onto the physical
            // capsule. The eye stays on the same quiet line.
            let rest = if distance < 1e-6 && line.is_some() && !airborne {
                bottom.y - target
            } else {
                0.
            };
            self.rest_offset += 0.34 * (rest - self.rest_offset);
            body_base.y += self.rest_offset;
        }
        body_base.y += self.shift;
        self.current = Frame {
            eye_base,
            body_base,
            pose,
            airborne,
        };
        if reset || correction {
            self.previous = self.current;
        }
        event
    }
}

fn step_length(line: Option<Flight>, movement: V, stride: f64) -> f64 {
    let speed = movement.length() / TICK_DURATION.as_secs_f64();
    let minimum = if speed <= 1.35 { 0. } else { speed / 4.1 };
    if let Some(f) = line {
        let along = movement.normalize_or_zero().dot(f.uphill).abs();
        if along > 0.25 {
            let spacing = f.depth / along;
            if spacing <= stride * 1.35 {
                return spacing * (minimum / spacing).ceil().max(1.);
            }
        }
    }
    stride.max(minimum)
}
