use super::{
    geometry::{Bounds, Contact, Solid},
    index::Index,
    point, Body, CAPSULE, NORMAL, ON_STEP_EDGE, SLEEP_TICKS, SPHERE,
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
    fn ground(&self, p: V, continuing: bool) -> Option<Contact> {
        let mut best: Option<Contact> = None;
        self.nearby(p, V::ZERO, |b| {
            let c = b.contact(p, self.half, self.radius);
            if c.gap.abs() <= SKIN
                && (self.walkable(c.normal)
                    || continuing
                        && c.normal.y > 0.
                        && self.walkable(b.upward_face(self.foot(p, c))))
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
    fn foot(&self, p: V, c: Contact) -> V {
        p - UP * self.half - (self.radius + c.gap) * c.normal
    }

    fn upward_face(&self, p: V, c: Contact) -> V {
        let mut found = V::ZERO;
        self.nearby(p, V::ZERO, |b| {
            if b.id() == c.id {
                found = b.upward_face(self.foot(p, c));
            }
        });
        found
    }

    // Assist descent around a steep edge only if another walkable
    // surface lies a step below. At a cliff the character must fall freely.
    fn lower_tread(&self, p: V, edge: Contact, height: f64) -> bool {
        let lip = self.foot(p, edge).y;
        let down = -UP * (height + SKIN);
        let mut found = false;
        self.nearby(p, down, |solid| {
            if found {
                return;
            }
            if let Some((t, c)) = solid.cast(p, down, self.half, self.radius) {
                let point = self.foot(p + down * t, c);
                let drop = lip - point.y;
                found =
                    drop > SKIN && drop <= height + SKIN && self.walkable(solid.upward_face(point));
            }
        });
        found
    }

    // Check exactly the requested path. On a rounded edge the centre can
    // still be below the tread. Compare the two actual surface heights.
    fn stair(&self, p: V, across: V, height: f64, floor: Contact) -> Option<V> {
        let up = UP * (height + SKIN);
        let rise = up * self.cast(p, up).map_or(1., |hit| hit.0);
        if rise.y <= SKIN || self.cast(p + rise, across).is_some() {
            return None;
        }
        let high = p + rise + across;
        let (t, foot) = self.cast(high, -rise)?;
        let end = high - rise * t;
        if !self.walkable(self.upward_face(end, foot)) {
            return None;
        }
        let step = self.foot(end, foot).y - self.foot(p, floor).y;
        if step > height + 1e-5 || step > rise.y + SKIN {
            return None;
        }
        Some(end)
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
            q.ground(p, b.kind == ON_STEP_EDGE)
        } else {
            None
        };
        let walking = support.is_some();
        let mut stepping = false;
        let mut delta = if let Some(floor) = support {
            v = across;
            if q.walkable(floor.normal) {
                tangent(across, floor.normal)
            } else {
                across
            }
        } else {
            v.y += b.gravity as f64;
            v
        };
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
            let mut walkable = q.walkable(c.normal);
            if let Some(floor) =
                support.filter(|_| pass == 0 && c.normal.y >= 0. && across.dot(c.normal) < 0.)
            {
                let hit = p + delta * time;
                let face = q.upward_face(hit, c);
                // A shallow lip can give a walkable radial normal even
                // when the tread is higher than the configured step.
                let lip = c.normal.y > 0. && q.walkable(face) && face.dot(c.normal) < 1. - 1e-9;
                if lip && q.foot(hit, c).y - q.foot(p, floor).y > b.step as f64 + SKIN {
                    walkable = false;
                } else if b.step > 0 && !walkable && (lip || c.normal.y == 0.) {
                    if let Some(end) = q.stair(p, across, b.step as f64, floor) {
                        stepping = true;
                        p = end;
                        v = across;
                        break;
                    }
                }
            }
            p += delta * time;
            delta *= 1. - time;
            let n = c.normal;
            if character && walkable && v.y <= 0. {
                // Keep the controller's horizontal speed on changing grades.
                v = horizontal(v);
                delta = tangent(horizontal(delta), n);
            } else if walking && n.y >= 0. && !walkable {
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
            let down = -UP * ((across.length() * slope).max(b.step as f64) + SKIN);
            if let Some((t, c)) = q.cast(p, down) {
                if q.walkable(c.normal)
                    || b.step > 0
                        && q.walkable(q.upward_face(p + down * t, c))
                        && q.lower_tread(p + down * t, c, b.step as f64)
                {
                    stepping = !q.walkable(c.normal);
                    p += down * t;
                }
            }
        }
        let end = Position {
            x: p.x.round() as i32,
            y: p.y.round() as i32,
            z: p.z.round() as i32,
        };
        let ground = q.ground(point(end), false);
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
            b.kind = if stepping && ground.is_none() {
                ON_STEP_EDGE
            } else {
                CAPSULE
            };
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
