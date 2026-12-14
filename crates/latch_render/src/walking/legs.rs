use super::{step_length, Event, Flight, Terrain, V};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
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

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub hips: V,
    pub forward: V,
    pub legs: [Leg; 2],
    pub length: f64,
}

fn side(i: usize) -> f64 {
    if i == 0 {
        -1.
    } else {
        1.
    }
}

impl Pose {
    fn solve(hips: V, forward: V, length: f64, feet: [V; 2], planted: [bool; 2]) -> Self {
        let legs = std::array::from_fn(|i| {
            let hip = hips + forward.cross(V::Y) * side(i) * 0.107 * length;
            let ankle = feet[i] + V::Y * 0.065 * length;
            let d = ankle - hip;
            let axis = d.normalize_or_zero();
            let pole = (forward - axis * forward.dot(axis)).normalize_or_zero();
            let knee =
                hip + d * 0.5 + pole * 0.5 * (length * length - d.length_squared()).max(0.).sqrt();
            Leg {
                hip,
                knee,
                foot: feet[i],
                planted: planted[i],
                normal: V::Y,
                heading: forward,
            }
        });
        Self {
            hips,
            forward,
            legs,
            length,
        }
    }

    // Check the displayed sole too. A straight chord between two legal
    // swing poses can pass through the corner of a riser.
    pub(super) fn clear_swing(self, terrain: &Terrain) -> Self {
        let mut feet = self.legs.map(|leg| leg.foot);
        for (i, leg) in self.legs.iter().enumerate() {
            if leg.planted {
                continue;
            }
            let along = glam::DQuat::from_rotation_arc(V::Y, leg.normal) * leg.heading;
            let extent = along * 0.104 * self.length;
            for edge in [-extent, V::ZERO, extent] {
                if let Some(y) = terrain.floor(leg.foot + edge, 0.45, 0.01) {
                    feet[i].y = feet[i].y.max(y - edge.y);
                }
            }
        }
        let mut pose = Self::solve(
            self.hips,
            self.forward,
            self.length,
            feet,
            self.legs.map(|leg| leg.planted),
        );
        for (leg, source) in pose.legs.iter_mut().zip(self.legs) {
            leg.normal = source.normal;
            leg.heading = source.heading;
        }
        pose
    }

    pub(super) fn interpolate(self, b: Self, t: f64) -> Self {
        let feet = std::array::from_fn(|i| self.legs[i].foot.lerp(b.legs[i].foot, t));
        let locked = std::array::from_fn(|i| {
            if t == 1. {
                b.legs[i].planted
            } else if t == 0. {
                self.legs[i].planted
            } else {
                self.legs[i].planted && b.legs[i].planted
            }
        });
        let mut pose = Self::solve(
            self.hips.lerp(b.hips, t),
            {
                let yaw = self
                    .forward
                    .cross(b.forward)
                    .y
                    .atan2(self.forward.dot(b.forward));
                glam::DQuat::from_rotation_y(yaw * t) * self.forward
            },
            self.length,
            feet,
            locked,
        );
        for (i, leg) in pose.legs.iter_mut().enumerate() {
            let from = self.legs[i].heading;
            let to = b.legs[i].heading;
            leg.heading =
                glam::DQuat::from_rotation_y(from.cross(to).y.atan2(from.dot(to)) * t) * from;
            leg.normal = self.legs[i].normal.lerp(b.legs[i].normal, t).normalize();
        }
        pose
    }
}

pub(super) struct Gait {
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
}

impl Gait {
    pub fn new(length: f64) -> Self {
        Self {
            length,
            forward: V::X,
            feet: [V::ZERO; 2],
            locked: [false; 2],
            heading: [V::X; 2],
            swing: 0,
            from: V::ZERO,
            target: None,
            phase: 0.,
            hip_y: 0.,
            stopped: true,
        }
    }

    fn lateral(&self, i: usize) -> V {
        self.forward.cross(V::Y) * side(i) * 0.107 * self.length
    }

    // Look on either side of the prediction. Neither toe nor heel may
    // straddle a riser. Small slopes may differ across the sole.
    fn patch(&self, ground: &Terrain, p: V, direction: V) -> Option<V> {
        for shift in [0., 0.04, -0.04, 0.08, -0.08, 0.12, -0.12, 0.16, -0.16] {
            let q = p + direction * shift * self.length;
            let Some(y) = ground.floor(q, 0.32, 0.36) else {
                continue;
            };
            let r = q.with_y(y);
            let edge = self.forward * 0.104 * self.length;
            if [-edge, edge].iter().all(|&e| {
                ground
                    .floor(r + e, 0.36, 0.36)
                    .is_some_and(|h| (h - y).abs() < 0.065 * self.length)
            }) {
                return Some(r);
            }
        }
        None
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
        let l = self.length;
        let distance = movement.length();
        let walking = distance > 1e-6;
        let dir = if walking {
            movement / distance
        } else {
            self.forward
        };
        let was_locked = self.locked;
        let mut event = None;
        let angle = self.forward.cross(dir).y.atan2(self.forward.dot(dir));
        let turn = angle.abs() > 1.4;
        if walking {
            self.forward = if restart {
                dir
            } else {
                glam::DQuat::from_rotation_y(angle.clamp(-0.36, 0.36)) * self.forward
            };
        }
        if restart || air {
            self.phase = 0.;
            self.target = None;
            for i in 0..2 {
                let nominal = base + self.lateral(i);
                let foot = if air {
                    None
                } else {
                    self.patch(ground, nominal, self.forward)
                };
                self.feet[i] =
                    foot.unwrap_or(nominal + V::Y * l * 0.11 - self.forward * side(i) * l * 0.15);
                self.locked[i] = foot.is_some();
            }
            self.hip_y = base.y + l * 0.97;
            self.stopped = true;
        } else if walking && !turn {
            let step = step_length(line, movement, l * 0.59);
            let i = self.swing;
            let bound = step > l * 0.86;
            if self.phase == 0. || self.stopped {
                self.from = self.feet[i];
                self.locked[i] = false;
                self.target = None;
                self.stopped = false;
            }
            self.phase = (self.phase + distance / step).min(1.);
            let t = self.phase;
            if t < 0.72 || self.target.is_none() {
                let future =
                    base + dir * ((1. - t) * step + (step * 0.42).min(l * 0.26)) + self.lateral(i);
                let future = match line {
                    Some(f) if (step * dir.dot(f.uphill).abs() - f.depth).abs() < 0.001 => {
                        f.next_tread(future, self.feet[1 - i], dir)
                    }
                    _ => future,
                };
                let h = line.map_or(base.y, |f| f.height(future));
                self.target = self.patch(ground, future.with_y(h), dir);
            }
            let to = self
                .target
                .unwrap_or(base + self.lateral(i) + V::Y * 0.12 * l);
            // Arrive while the new foot is still ahead of the hips. Without
            // this phase correction rounding a stride up to whole ticks
            // leaves the loaded foot progressively farther behind.
            if self.target.is_some()
                && line.is_some_and(|f| (step * dir.dot(f.uphill).abs() - f.depth).abs() < 0.001)
            {
                let left = (to - base - self.lateral(i)).dot(dir) - step * 0.50;
                let desired = 1. - left / step;
                self.phase = t.max(desired.min(t + distance / step)).min(1.);
            }
            let t = self.phase;
            // Raise before advancing, pass the intervening lips, lower after.
            let s = ((t - 0.15) / 0.70).clamp(0., 1.);
            let blend = s * s * (3. - 2. * s);
            let mut foot = self.from.lerp(to, blend);
            let apex = self.from.y.max(to.y) + l * if bound { 0.18 } else { 0.10 };
            let lift = if t < 0.5 {
                (self.from.y, t * 2.)
            } else {
                (to.y, (1. - t) * 2.)
            };
            foot.y = lift.0 + (apex - lift.0) * (lift.1 * PI * 0.5).sin();
            // Keep a bounding foot in front of the knee, even when the
            // distant landing is more than a leg length above takeoff.
            if bound {
                foot.y = foot.y.min(base.y + l * 0.47);
                let reach = (foot - base).with_y(0.).clamp_length_max(l * 0.56);
                foot.x = base.x + reach.x;
                foot.z = base.z + reach.z;
                // A ballistic interval replaces an unreachable stretched stance.
                if t > 0.23 {
                    self.locked[1 - i] = false;
                }
            }
            if t >= 1. {
                self.phase = 0.;
                self.swing ^= 1;
                foot = to;
                let reachable = (to - base - self.lateral(i)).length() < 0.68 * l;
                self.locked[i] = self.target.is_some() && reachable;
                event = Some(if self.locked[i] {
                    Event::Contact { foot: i, point: to }
                } else {
                    Event::MissedPlant { foot: i }
                });
            }
            self.feet[i] = foot;
        } else {
            // Finish a swing quietly at a stop or pivot. Never drag a plant.
            self.phase = 0.;
            self.stopped = !walking;
            for i in 0..2 {
                let home = base + self.lateral(i);
                let misplaced = (home - self.feet[i]).with_y(0.).length() > l * 0.24
                    || (home.y - self.feet[i].y).abs() > 0.19 * l;
                // Retain the other loaded foot during the pivot or final
                // settling step. Only release it after the new support holds.
                if (turn && i == self.swing) || (!turn && misplaced && self.locked[1 - i]) {
                    self.locked[i] = false;
                }
                if !self.locked[i] {
                    if let Some(to) = self.patch(ground, home, self.forward) {
                        self.feet[i] = self.feet[i].lerp(to, 0.38);
                        if !turn && self.feet[i].distance(to) < 0.012 * l {
                            self.feet[i] = to;
                            self.locked[i] = true;
                        }
                    }
                }
            }
        }

        // Project the desired hips onto the intersection of the two reach
        // intervals. Prefer the loaded foot. Release an impossible lock.
        let mut ceiling = base.y + 1.04 * l;
        for i in 0..2 {
            if !self.locked[i] {
                continue;
            }
            let r = (self.feet[i] - base - self.lateral(i)).with_y(0.).length();
            let max_y = self.feet[i].y + 0.065 * l + ((0.995 * l).powi(2) - r * r).max(0.).sqrt();
            if max_y < base.y + 0.68 * l {
                self.locked[i] = false;
            } else {
                ceiling = ceiling.min(max_y);
            }
        }
        if walking && self.phase > 0.45 {
            if let Some(to) = self.target {
                // Start accepting the lower tread before the foot touches.
                let blend = ((self.phase - 0.45) / 0.55).clamp(0., 1.);
                let low = (to.y + 0.995 * l).max(base.y + 0.68 * l);
                ceiling = ceiling.min(ceiling + (low - ceiling) * blend * blend);
            }
        }
        let flight = walking && !air && step_length(line, movement, l * 0.59) > l * 0.86;
        let amplitude = if flight { 0.085 } else { 0.035 };
        let desired = base.y + l * (0.964 + amplitude * (PI * self.phase).sin());
        self.hip_y = (self.hip_y + (desired - self.hip_y) * 0.58).min(ceiling);
        let hips = base.with_y(self.hip_y);
        for i in 0..2 {
            if self.locked[i] {
                continue;
            }
            let origin = hips + self.lateral(i) - V::Y * 0.065 * l;
            self.feet[i] = origin + (self.feet[i] - origin).clamp_length_max(l * 0.993);
        }
        if let Some(Event::Contact { foot, .. }) = event {
            if !self.locked[foot] {
                event = Some(Event::MissedPlant { foot });
            }
        }
        let mut normals = [V::Y; 2];
        for (i, normal) in normals.iter_mut().enumerate() {
            let p = self.feet[i];
            if let Some((_, n)) = ground.surface(p, 0.02, 0.08) {
                *normal = n;
            }
        }
        let mut pose = Pose::solve(hips, self.forward, l, self.feet, self.locked);
        for (i, leg) in pose.legs.iter_mut().enumerate() {
            if restart || !was_locked[i] || !leg.planted {
                self.heading[i] = self.forward;
            }
            leg.heading = self.heading[i];
            leg.normal = normals[i];
        }
        (pose, event)
    }
}
