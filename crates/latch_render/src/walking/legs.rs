use super::{step_length, Event, Flight, Terrain, V};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub hip: V,
    pub knee: V,
    /// Centre of the sole at ground level.
    pub foot: V,
    pub planted: bool,
    pub normal: V,
    /// Horizontal shoe heading, held through stance even on a bend.
    pub heading: V,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub hips: V,
    pub forward: V,
    pub legs: [Leg; 2],
    pub length: f64,
    fit: Fit,
}

fn side(index: usize) -> f64 {
    if index == 0 {
        -1.
    } else {
        1.
    }
}

const SOLE_TOLERANCE: f64 = 0.065;
const ANKLE: f64 = 0.065;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    pub hip_offset: f64,
    pub ankle: f64,
    pub half_sole: f64,
}
impl Fit {
    pub fn new(length: f64) -> Self {
        Self {
            hip_offset: 0.107 * length,
            ankle: ANKLE * length,
            half_sole: SOLE_HALF_LENGTH * length,
        }
    }
}
const SOLE_HALF_LENGTH: f64 = 0.104;
const EXTENSION: f64 = 0.997;
const WALK_STRIDE: f64 = 0.59;
const BOUND_STRIDE: f64 = 0.86;
const PLANT_REACH: f64 = 0.68;
const LOWEST_HIP: f64 = 0.68;
pub(crate) const TURN_RATE: f64 = 0.36;
const PIVOT_ANGLE: f64 = 1.4;
const COMMIT_PHASE: f64 = 0.72;
const TAKEOFF_PHASE: f64 = 0.23;
const LANDING_BLEND_START: f64 = 0.45;
const WALK_HEIGHT: f64 = 0.899;
const WALK_LIFT: f64 = 0.035;
const BOUND_LIFT: f64 = 0.085;
const HIP_RESPONSE: f64 = 0.58;
const SUPPORT_TOLERANCE: f64 = 0.002;
const STOP_BLEND: f64 = 0.20;
const TOUCHDOWN_TICKS: u8 = 6;
const RECOVERY_BLEND: f64 = 0.32;
const SETTLE_DISTANCE: f64 = 0.012;

impl Pose {
    pub fn ankle_height(&self) -> f64 {
        self.fit.ankle
    }
    // Distant rigid silhouette, no probes, locks or IK.
    pub(crate) fn standing(bottom: V, yaw: f64, length: f64, fit: Fit) -> Self {
        let forward = V::new(yaw.sin(), 0., yaw.cos());
        let hips = bottom + V::Y * (length + fit.ankle);
        let legs = std::array::from_fn(|index| {
            let hip = hips + forward.cross(V::Y) * side(index) * fit.hip_offset;
            Leg {
                hip,
                knee: hip - V::Y * length * 0.5,
                foot: hip - V::Y * (length + fit.ankle),
                planted: false,
                normal: V::Y,
                heading: forward,
            }
        });
        Self {
            hips,
            forward,
            legs,
            length,
            fit,
        }
    }

    fn solve(hips: V, forward: V, length: f64, fit: Fit, feet: [V; 2], planted: [bool; 2]) -> Self {
        let legs = std::array::from_fn(|index| {
            let hip = hips + forward.cross(V::Y) * side(index) * fit.hip_offset;
            let ankle = feet[index] + V::Y * fit.ankle;
            let bone = ankle - hip;
            let axis = bone.normalize_or_zero();
            let pole = (forward - axis * forward.dot(axis)).normalize_or_zero();
            let knee = hip
                + bone * 0.5
                + pole * 0.5 * (length * length - bone.length_squared()).max(0.).sqrt();
            Leg {
                hip,
                knee,
                foot: feet[index],
                planted: planted[index],
                normal: V::Y,
                heading: forward,
            }
        });
        Self {
            hips,
            forward,
            legs,
            length,
            fit,
        }
    }

    // Check the displayed sole too. A straight chord between two legal
    // swing poses can pass through the corner of a riser.
    pub(super) fn clear_swing(self, terrain: &Terrain) -> Self {
        let mut feet = self.legs.map(|leg| leg.foot);
        for (index, leg) in self.legs.iter().enumerate() {
            if leg.planted {
                continue;
            }
            let along = glam::DQuat::from_rotation_arc(V::Y, leg.normal) * leg.heading;
            let extent = along * self.fit.half_sole;
            for edge in [-extent, V::ZERO, extent] {
                if let Some(y) = terrain.floor(leg.foot + edge, 0.45, 0.01) {
                    feet[index].y = feet[index].y.max(y - edge.y);
                }
            }
        }
        let mut pose = Self::solve(
            self.hips,
            self.forward,
            self.length,
            self.fit,
            feet,
            self.legs.map(|leg| leg.planted),
        );
        for (leg, source) in pose.legs.iter_mut().zip(self.legs) {
            leg.normal = source.normal;
            leg.heading = source.heading;
        }
        pose
    }

    pub(crate) fn interpolate(self, next: Self, alpha: f64) -> Self {
        let feet =
            std::array::from_fn(|index| self.legs[index].foot.lerp(next.legs[index].foot, alpha));
        let locked = std::array::from_fn(|index| {
            if alpha == 1. {
                next.legs[index].planted
            } else if alpha == 0. {
                self.legs[index].planted
            } else {
                self.legs[index].planted && next.legs[index].planted
            }
        });
        let mut pose = Self::solve(
            self.hips.lerp(next.hips, alpha),
            {
                let yaw = self
                    .forward
                    .cross(next.forward)
                    .y
                    .atan2(self.forward.dot(next.forward));
                glam::DQuat::from_rotation_y(yaw * alpha) * self.forward
            },
            self.length,
            self.fit,
            feet,
            locked,
        );
        for (index, leg) in pose.legs.iter_mut().enumerate() {
            let from = self.legs[index].heading;
            let to = next.legs[index].heading;
            leg.heading =
                glam::DQuat::from_rotation_y(from.cross(to).y.atan2(from.dot(to)) * alpha) * from;
            leg.normal = self.legs[index]
                .normal
                .lerp(next.legs[index].normal, alpha)
                .normalize();
        }
        pose
    }
}

pub(super) struct Gait {
    pub fit: Fit,
    length: f64,
    forward: V,
    feet: [V; 2],
    locked: [bool; 2],
    heading: [V; 2],
    swing: usize,
    from: V,
    target: Option<V>,
    phase: f64,
    hip_y: f64,
    stopped: bool,
    idle_ticks: u8,
}

impl Gait {
    pub fn new(length: f64) -> Self {
        Self {
            length,
            fit: Fit::new(length),
            forward: V::Z,
            feet: [V::ZERO; 2],
            locked: [false; 2],
            heading: [V::X; 2],
            swing: 0,
            from: V::ZERO,
            target: None,
            phase: 0.,
            hip_y: 0.,
            stopped: true,
            idle_ticks: 0,
        }
    }

    fn lateral(&self, index: usize) -> V {
        self.forward.cross(V::Y) * side(index) * self.fit.hip_offset
    }

    // Look on either side of the prediction. Neither toe nor heel may
    // straddle a riser. Small slopes may differ across the sole.
    fn patch(&self, ground: &Terrain, prediction: V, direction: V) -> Option<V> {
        for shift in [0., 0.04, -0.04, 0.08, -0.08, 0.12, -0.12, 0.16, -0.16] {
            let sample =
                prediction + direction * shift * self.length.max(self.fit.half_sole / 0.16);
            let Some(y) = ground.floor(sample, 0.32, 0.36) else {
                continue;
            };
            let sole = sample.with_y(y);
            let edge = self.forward * self.fit.half_sole;
            if [-edge, edge].iter().all(|&edge_offset| {
                ground
                    .floor(sole + edge_offset, 0.36, 0.36)
                    .is_some_and(|height| (height - y).abs() < SOLE_TOLERANCE * self.length)
            }) {
                return Some(sole);
            }
        }
        None
    }

    fn max_hip(&self, foot: V, home: V) -> f64 {
        let radius_squared = (foot - home).with_y(0.).length_squared();
        foot.y
            + self.fit.ankle
            + ((self.length * EXTENSION).powi(2) - radius_squared)
                .max(0.)
                .sqrt()
    }

    pub fn step(
        &mut self,
        ground: &Terrain,
        base: V,
        movement: V,
        line: Option<Flight>,
        air: bool,
        restart: bool,
    ) -> (Pose, Option<Event>) {
        let length = self.length;
        let distance = movement.length();
        let walking = distance > 1e-6;
        if walking || restart || air {
            self.idle_ticks = 0;
        }
        let direction = if walking {
            movement / distance
        } else {
            self.forward
        };
        for (index, foot) in self.feet.iter().enumerate() {
            if self.locked[index]
                && !ground
                    .floor(*foot, 0.02, 0.02)
                    .is_some_and(|height| (height - foot.y).abs() < SUPPORT_TOLERANCE)
            {
                self.locked[index] = false;
            }
        }
        let mut resting_limit = f64::INFINITY;
        let was_locked = self.locked;
        let mut event = None;
        let angle = self
            .forward
            .cross(direction)
            .y
            .atan2(self.forward.dot(direction));
        let turn = angle.abs() > PIVOT_ANGLE;
        if walking {
            self.forward = if restart {
                direction
            } else {
                glam::DQuat::from_rotation_y(angle.clamp(-TURN_RATE, TURN_RATE)) * self.forward
            };
        }
        if restart || air {
            self.phase = 0.;
            self.target = None;
            for index in 0..2 {
                let nominal = base + self.lateral(index);
                let foot = if air {
                    None
                } else {
                    self.patch(ground, nominal, self.forward)
                };
                self.feet[index] = foot.unwrap_or(
                    nominal + V::Y * length * 0.11 - self.forward * side(index) * length * 0.15,
                );
                self.locked[index] = foot.is_some();
            }
            self.hip_y = base.y + self.fit.ankle + length * 0.905;
            self.stopped = true;
        } else if walking && !turn {
            let step = step_length(line, movement, length * WALK_STRIDE);
            let index = self.swing;
            let bound = step > length * BOUND_STRIDE;
            if self.phase == 0. || self.stopped {
                self.from = self.feet[index];
                self.locked[index] = false;
                self.target = None;
                self.stopped = false;
            }
            self.phase = (self.phase + distance / step).min(1.);
            let phase = self.phase;
            if phase < COMMIT_PHASE || self.target.is_none() {
                let future = base
                    + direction * ((1. - phase) * step + (step * 0.42).min(length * 0.26))
                    + self.lateral(index);
                let future = match line {
                    Some(flight)
                        if (step * direction.dot(flight.uphill).abs() - flight.depth).abs()
                            < 0.001 =>
                    {
                        flight.next_tread(future, self.feet[1 - index], direction)
                    }
                    _ => future,
                };
                let height = line.map_or(base.y, |flight| flight.height(future));
                self.target = self.patch(ground, future.with_y(height), direction);
            }
            let to = self
                .target
                .unwrap_or(base + self.lateral(index) + V::Y * 0.12 * length);
            // Arrive while the new foot is still ahead of the hips. Without
            // this phase correction rounding a stride up to whole ticks
            // leaves the loaded foot progressively farther behind.
            if self.target.is_some()
                && line.is_some_and(|flight| {
                    (step * direction.dot(flight.uphill).abs() - flight.depth).abs() < 0.001
                })
            {
                let left = (to - base - self.lateral(index)).dot(direction) - step * 0.50;
                let desired = 1. - left / step;
                self.phase = phase.max(desired.min(phase + distance / step)).min(1.);
            }
            // A short leg descending onto a wide tread can be a tick or
            // two short of its target. Keep the loaded foot while the hips
            // catch up, or land early when that support is about to run out.
            if !bound && self.target.is_some() {
                let home = base + self.lateral(index);
                let minimum = base.y + LOWEST_HIP * length;
                let ready =
                    self.max_hip(to, home) >= minimum && to.distance(home) < PLANT_REACH * length;
                let stance = 1 - index;
                if !ready && (to - home).dot(direction) > distance && self.locked[stance] {
                    self.phase = self.phase.min(0.97);
                } else if ready
                    && self.phase > 0.6
                    && self.locked[stance]
                    && self.max_hip(self.feet[stance], base + movement + self.lateral(stance))
                        < minimum
                {
                    self.phase = 1.;
                }
            }
            let phase = self.phase;
            // Raise before advancing, pass the intervening lips, lower after.
            let progress = ((phase - 0.15) / 0.70).clamp(0., 1.);
            let blend = progress * progress * (3. - 2. * progress);
            let mut foot = self.from.lerp(to, blend);
            let apex = self.from.y.max(to.y) + length * if bound { 0.18 } else { 0.10 };
            let lift = if phase < 0.5 {
                (self.from.y, phase * 2.)
            } else {
                (to.y, (1. - phase) * 2.)
            };
            foot.y = lift.0 + (apex - lift.0) * (lift.1 * PI * 0.5).sin();
            // Keep a bounding foot in front of the knee, even when the
            // distant landing is more than a leg length above takeoff.
            if bound {
                foot.y = foot.y.min(base.y + length * 0.47);
                let reach = (foot - base).with_y(0.).clamp_length_max(length * 0.56);
                foot.x = base.x + reach.x;
                foot.z = base.z + reach.z;
                // A ballistic interval replaces an unreachable stretched stance.
                if phase > TAKEOFF_PHASE {
                    self.locked[1 - index] = false;
                }
            }
            if phase >= 1. {
                self.phase = 0.;
                self.swing ^= 1;
                foot = to;
                let reachable = (to - base - self.lateral(index)).length() < PLANT_REACH * length;
                self.locked[index] = self.target.is_some()
                    && reachable
                    && ground
                        .floor(to, 0.30, 0.30)
                        .is_some_and(|height| (height - to.y).abs() < SUPPORT_TOLERANCE);
                event = Some(if self.locked[index] {
                    Event::Contact {
                        foot: index,
                        point: to,
                    }
                } else {
                    Event::MissedPlant { foot: index }
                });
            }
            self.feet[index] = foot;
        } else {
            // Finish a swing quietly at a stop or pivot. Never drag a plant.
            self.phase = 0.;
            self.stopped = !walking;
            // After a bound both feet may still be in flight. Give the
            // leading shoe a finite time to touch down rather than letting
            // both drift asymptotically toward the floor.
            let touchdown = !walking && !self.locked.contains(&true);
            let remaining = TOUCHDOWN_TICKS.saturating_sub(self.idle_ticks).max(1);
            if !walking {
                self.idle_ticks = self.idle_ticks.saturating_add(1);
            }
            for index in 0..2 {
                let home = base + self.lateral(index);
                let Some(to) = self.patch(ground, home, self.forward) else {
                    continue;
                };
                resting_limit = resting_limit.min(self.max_hip(to, home));
                let misplaced = self.feet[index].distance(to) > SETTLE_DISTANCE * length;
                if (turn && index == self.swing) || (!turn && misplaced && self.locked[1 - index]) {
                    self.locked[index] = false;
                }
                if !self.locked[index] {
                    let separation = (to - self.feet[index]).with_y(0.).length();
                    let lift = separation.min(length * 0.3) * 0.28;
                    let destination = to + V::Y * lift;
                    self.feet[index] = if touchdown && index == self.swing {
                        self.feet[index].lerp(to, 1. / f64::from(remaining))
                    } else {
                        self.feet[index].lerp(destination, RECOVERY_BLEND)
                    };
                    if !turn && self.feet[index].distance(to) < SETTLE_DISTANCE * length {
                        self.feet[index] = to;
                        self.locked[index] = true;
                    }
                }
            }
        }

        // Project the desired hips onto the intersection of the two reach
        // intervals. Prefer the loaded foot. Release an impossible lock.
        let resting = !walking && !air;
        let mut ceiling = if resting {
            f64::INFINITY
        } else {
            base.y + self.fit.ankle + 0.975 * length
        };
        for index in 0..2 {
            if !self.locked[index] {
                continue;
            }
            let max_y = self.max_hip(self.feet[index], base + self.lateral(index));
            if max_y < base.y + LOWEST_HIP * length {
                self.locked[index] = false;
            } else {
                ceiling = ceiling.min(max_y);
            }
        }
        if walking && self.phase > LANDING_BLEND_START {
            if let Some(to) = self.target {
                // Start accepting the lower tread before the foot touches.
                let blend =
                    ((self.phase - LANDING_BLEND_START) / (1. - LANDING_BLEND_START)).clamp(0., 1.);
                let low =
                    (to.y + self.fit.ankle + 0.932 * length).max(base.y + LOWEST_HIP * length);
                ceiling = ceiling.min(ceiling + (low - ceiling) * blend * blend);
            }
        }
        let flight = walking
            && !air
            && step_length(line, movement, length * WALK_STRIDE) > length * BOUND_STRIDE;
        let amplitude = if flight { BOUND_LIFT } else { WALK_LIFT };
        let desired = if resting && self.locked.iter().any(|locked| *locked) {
            ceiling.min(resting_limit)
        } else {
            base.y + self.fit.ankle + length * (WALK_HEIGHT + amplitude * (PI * self.phase).sin())
        };
        let ease = if resting { STOP_BLEND } else { HIP_RESPONSE };
        self.hip_y = (self.hip_y + (desired - self.hip_y) * ease).min(ceiling);
        let hips = base.with_y(self.hip_y);
        for index in 0..2 {
            if self.locked[index] {
                continue;
            }
            let origin = hips + self.lateral(index) - V::Y * self.fit.ankle;
            self.feet[index] =
                origin + (self.feet[index] - origin).clamp_length_max(length * EXTENSION);
        }
        if let Some(Event::Contact { foot, .. }) = event {
            if !self.locked[foot] {
                event = Some(Event::MissedPlant { foot });
            }
        }
        let mut normals = [V::Y; 2];
        for (index, normal) in normals.iter_mut().enumerate() {
            let point = self.feet[index];
            if let Some((_, normal_axis)) = ground.surface(point, 0.02, 0.08) {
                *normal = normal_axis;
            }
        }
        let mut pose = Pose::solve(hips, self.forward, length, self.fit, self.feet, self.locked);
        for (index, leg) in pose.legs.iter_mut().enumerate() {
            if restart || !was_locked[index] || !leg.planted {
                self.heading[index] = self.forward;
            }
            leg.heading = self.heading[index];
            leg.normal = normals[index];
        }
        (pose, event)
    }
}
