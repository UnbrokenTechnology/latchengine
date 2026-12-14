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

pub(super) struct Scene<'a>(pub &'a Index, pub &'a Index);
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
        self.scene.0.visit(area, &mut visit);
        self.scene.1.visit(area, visit);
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
                    c.normal.y > old.normal.y || c.normal.y == old.normal.y && c.key < old.key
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
                if c.key == body.support && encode(c.normal) == body.normal {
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
                if c.gap < -1e-6 && worst.is_none_or(|old| (c.gap, c.key) < (old.gap, old.key)) {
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
                    (t, -c.normal.y, c.key) < (time, -old.normal.y, old.key)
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
        if !self.walkable(landing.normal) || landing.key != wall.key {
            return None;
        }
        let (t, foot) = self.cast(high + across, -rise)?;
        if foot.key != wall.key || foot.normal.y <= 0. {
            return None;
        }
        Some((high + across - rise * t, !self.walkable(foot.normal)))
    }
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

impl Scene<'_> {
    pub fn advance(
        &self,
        start: Position,
        velocity: Velocity,
        mut b: Body,
    ) -> (Position, Velocity, Body) {
        let q = Query {
            scene: self,
            half: b.half_segment as f64,
            radius: b.radius as f64,
            limit: b.slope as f64 / NORMAL,
        };
        if b.asleep() && velocity == Velocity::default() && q.can_sleep(point(start), b) {
            return (start, velocity, b);
        }
        let previous_support = b.ground();
        let mut p = q.recover(point(start));
        let mut v = V::new(velocity.x as f64, velocity.y as f64, velocity.z as f64);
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
            && (walking || b.kind == CLIMBING && velocity.y == 0);
        for pass in 0..MAX_SLIDES {
            if delta.length_squared() < 1e-12 {
                break;
            }
            let Some((time, c)) = q.cast(p, delta) else {
                p += delta;
                break;
            };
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
            b.support = c.key;
            b.normal = encode(c.normal);
            if character && v.y <= 0. {
                v.y = 0.;
            }
        } else {
            b.support = crate::Key(0);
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
            && velocity == speed
        {
            (b.rest + 1).min(SLEEP_TICKS)
        } else {
            0
        };
        (end, speed, b)
    }
}
