use super::{
    geometry::{Bounds, Contact, Solid},
    index::Index,
    point, Body, CAPSULE, CLIMBING, NORMAL, SLEEP_TICKS, SPHERE,
};
use crate::{Position, Velocity};
use glam::DVec3 as V;

// Half a unit of rounding on three coordinates is at most sqrt(3)/2.
const SKIN: f64 = 1.;
const UP: V = V::Y;
const MAX_SLIDES: usize = 12;

/// An immutable view of the level for any number of independent movements.
pub struct Scene<'a> {
    level: &'a Index,
    copies: Option<&'a Index>,
}

/// Obstacle number and outward normal of a blocking contact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub body: u64,
    pub normal: [f64; 3],
}

/// Keep the returned body for the next tick, including its rest and stair state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub position: Position,
    pub velocity: Velocity,
    pub body: Body,
}

impl Motion {
    pub fn ground(&self) -> Option<super::Ground> {
        self.body.ground()
    }
    pub fn hit(&self) -> Option<Hit> {
        self.body.hit()
    }
}

struct Query<'a> {
    scene: &'a Scene<'a>,
    half: f64,
    radius: f64,
    limit: f64,
}

impl Query<'_> {
    fn nearby(&self, p: V, d: V, mut visit: impl FnMut(&Solid)) {
        let extent = V::splat(self.radius + SKIN) + UP * self.half;
        let area = Bounds {
            lo: p.min(p + d) - extent,
            hi: p.max(p + d) + extent,
        };
        self.scene.level.visit(area, &mut visit);
        if let Some(copies) = self.scene.copies {
            copies.visit(area, visit);
        }
    }
    fn walkable(&self, n: V) -> bool {
        n.y > 0. && n.y + 1e-9 >= self.limit
    }
    fn ground(&self, p: V) -> Option<Contact> {
        let mut best: Option<Contact> = None;
        self.nearby(p, V::ZERO, |b| {
            let c = b.contact(p, self.half, self.radius);
            if c.gap.abs() <= SKIN
                && self.walkable(c.normal)
                && best.is_none_or(|old| {
                    c.normal.y > old.normal.y || c.normal.y == old.normal.y && c.id < old.id
                })
            {
                best = Some(c)
            }
        });
        best
    }
    // A sleeping body can lose support even if its own state is unchanged,
    // for instance when a server replaces a border copy.
    fn can_sleep(&self, p: V, body: Body) -> bool {
        let mut supported = false;
        let mut disturbed = false;
        self.nearby(p, V::ZERO, |solid| {
            let c = solid.contact(p, self.half, self.radius);
            if c.gap < -SKIN {
                disturbed = true;
            }
            if c.gap.abs() <= SKIN && self.walkable(c.normal) {
                if c.id == body.support && encode(c.normal) == body.normal {
                    supported = true;
                } else {
                    // Re-evaluate ties on a join.
                    disturbed = true;
                }
            }
        });
        supported && !disturbed
    }

    fn recover(&self, mut p: V) -> V {
        // Resolve genuine initial overlap. Ignore roundoff when choosing
        // between touching neighbours, especially at flush joins.
        for _ in 0..MAX_SLIDES {
            let mut worst: Option<Contact> = None;
            self.nearby(p, V::ZERO, |b| {
                let c = b.contact(p, self.half, self.radius);
                if c.gap < -1e-6 && worst.is_none_or(|old| (c.gap, c.id) < (old.gap, old.id)) {
                    worst = Some(c)
                }
            });
            let Some(c) = worst else { break };
            p -= c.gap * c.normal;
        }
        p
    }
    fn cast(&self, p: V, d: V) -> Option<(f64, Contact)> {
        let mut best: Option<(f64, Contact)> = None;
        self.nearby(p, d, |b| {
            if let Some((t, c)) = b.cast(p, d, self.half, self.radius) {
                if best.is_none_or(|(time, old)| {
                    (t, -c.normal.y, c.id) < (time, -old.normal.y, old.id)
                }) {
                    best = Some((t, c))
                }
            }
        });
        best
    }
    // Move only the requested horizontal distance. A longer probe checks
    // that the rounded foot can actually reach a walkable tread. It is not
    // part of the motion, and cannot move us through a wall or a ceiling.
    fn stair(&self, p: V, across: V, height: f64, wall: Contact) -> Option<(V, bool)> {
        if height <= 0. || wall.normal.y < -1e-6 || across.dot(wall.normal) >= 0. {
            return None;
        }
        let up = UP * (height + SKIN);
        let rise = up * self.cast(p, up).map_or(1., |hit| hit.0);
        if rise.y <= SKIN {
            return None;
        }
        let high = p + rise;
        let reach = across.normalize() * (across.length() + self.radius);
        if self.cast(high, reach).is_some() {
            return None;
        }
        let (_, landing) = self.cast(high + reach, -rise)?;
        if !self.walkable(landing.normal) || landing.id != wall.id {
            return None;
        }
        let (t, foot) = self.cast(high + across, -rise)?;
        if foot.id != wall.id || foot.normal.y <= 0. {
            return None;
        }
        Some((high + across - rise * t, !self.walkable(foot.normal)))
    }
}

fn vector(v: Velocity) -> V {
    V::new(v.x as f64, v.y as f64, v.z as f64)
}
fn encode(normal: V) -> [i32; 3] {
    normal.to_array().map(|a| (a * NORMAL).round() as i32)
}
fn horizontal(v: V) -> V {
    V::new(v.x, 0., v.z)
}
fn tangent(across: V, n: V) -> V {
    across - UP * (across.dot(n) / n.y)
}
fn slide(v: V, n: V) -> V {
    v - n * v.dot(n).min(0.)
}

impl<'a> Scene<'a> {
    pub fn new(level: &'a Index) -> Self {
        Self {
            level,
            copies: None,
        }
    }
    pub fn with_copies(mut self, copies: &'a Index) -> Self {
        self.copies = Some(copies);
        self
    }

    fn query(&self, b: Body) -> Query<'_> {
        Query {
            scene: self,
            half: b.half_segment as f64,
            radius: b.radius as f64,
            limit: b.slope as f64 / NORMAL,
        }
    }

    /// First hit along one tick of straight travel, without gravity or sliding.
    /// The returned fraction ranges from zero to one.
    pub fn sweep(&self, start: Position, travel: Velocity, body: Body) -> Option<(f64, Contact)> {
        self.query(body).cast(point(start), vector(travel))
    }

    /// Carry out one tick of desired velocity, gravity and contact response.
    /// The caller chooses the desired velocity, including any continuing fall.
    pub fn advance(&self, start: Position, desired: Velocity, mut b: Body) -> Motion {
        let q = self.query(b);
        b.obstacle = 0;
        b.obstacle_normal = [0; 3];
        if b.asleep() && desired == Velocity::default() && q.can_sleep(point(start), b) {
            return Motion {
                position: start,
                velocity: desired,
                body: b,
            };
        }
        let previous_support = b.ground();
        let mut p = q.recover(point(start));
        let mut v = vector(desired);
        let character = b.kind != SPHERE;
        let across = horizontal(v);
        let support = if character && v.y <= 0. && b.gravity <= 0 {
            q.ground(p)
        } else {
            None
        };
        let walking = support.is_some();
        let mut stepping = false;
        let mut delta = if let Some(floor) = support {
            v = across;
            tangent(across, floor.normal)
        } else {
            v.y += b.gravity as f64;
            v
        };
        let can_step = character
            && b.step > 0
            && across != V::ZERO
            && (walking || b.kind == CLIMBING && desired.y == 0);
        let mut hit_obstacle = false;
        for pass in 0..MAX_SLIDES {
            if delta.length_squared() < 1e-12 {
                break;
            }
            let Some((time, c)) = q.cast(p, delta) else {
                p += delta;
                break;
            };
            // A floor at time zero must not hide a subsequent wall hit.
            if !hit_obstacle && (pass == 0 || !q.walkable(c.normal)) {
                b.obstacle = c.id;
                b.obstacle_normal = encode(c.normal);
                hit_obstacle = !q.walkable(c.normal);
            }
            if pass == 0 && can_step && !q.walkable(c.normal) {
                if let Some((end, more)) = q.stair(p, across, b.step as f64, c) {
                    stepping = more;
                    p = end;
                    v = across;
                    break;
                }
            }
            p += delta * time;
            delta *= 1. - time;
            let n = c.normal;
            if character && q.walkable(n) && v.y <= 0. {
                // Keep the controller's horizontal speed on changing grades.
                v = horizontal(v);
                delta = tangent(horizontal(delta), n);
            } else if character && walking && n.y >= 0. && !q.walkable(n) {
                let side = horizontal(n).normalize_or_zero();
                delta = slide(delta, side);
                v = slide(v, side);
            } else {
                v = slide(v, n);
                delta = slide(delta, n);
            }
        }
        if walking && !stepping && across != V::ZERO {
            // Only a supported, non-jumping character follows a descending
            // surface. Do not pull a falling character down to a platform.
            let slope = (1. - q.limit * q.limit).max(0.).sqrt() / q.limit;
            let down = -UP * (across.length() * slope + SKIN);
            if let Some((t, c)) = q.cast(p, down) {
                if q.walkable(c.normal) {
                    p += down * t;
                }
            }
        }
        let end = Position {
            x: p.x.round() as i32,
            y: p.y.round() as i32,
            z: p.z.round() as i32,
        };
        let ground = q.ground(point(end));
        if let Some(c) = ground {
            b.support = c.id;
            b.normal = encode(c.normal);
            if character && v.y <= 0. {
                v.y = 0.;
            }
        } else {
            b.support = 0;
            b.normal = [0; 3];
        }
        if character {
            b.kind = if stepping { CLIMBING } else { CAPSULE };
        }
        let speed = Velocity::new(v.x.round() as i32, v.y.round() as i32, v.z.round() as i32);
        b.rest = if ground.is_some()
            && previous_support.is_none_or(|floor| floor.body == b.support)
            && end == start
            && speed == Velocity::default()
            && desired == speed
        {
            (b.rest + 1).min(SLEEP_TICKS)
        } else {
            0
        };
        Motion {
            position: end,
            velocity: speed,
            body: b,
        }
    }
}
