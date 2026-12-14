use super::{
    geometry::{Bounds, Contact, Solid},
    index::Index,
    point, Body, CAPSULE, NORMAL, ON_STEP_EDGE, SLEEP_TICKS, SPHERE, UNSUPPORTED,
};
use crate::{Position, Velocity};
use glam::DVec3 as V;

// Half a unit of rounding on three coordinates is at most sqrt(3)/2.
const SKIN: f64 = 1.;
const UP: V = V::Y;
const MAX_SLIDES: usize = 12;

/// An immutable view of the level for any number of independent movements.
pub struct Scene<'a> {
    pub(super) level: &'a Index,
    pub(super) copies: Option<&'a Index>,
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

pub(super) struct Query<'a> {
    pub(super) step: f64,
    pub(super) scene: &'a Scene<'a>,
    half: f64,
    pub(super) radius: f64,
    pub(super) limit: f64,
}

impl Query<'_> {
    pub(super) fn nearby(&self, p: V, d: V, mut visit: impl FnMut(&Solid)) {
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
    fn support(
        &self,
        p: V,
        continuing: bool,
        character: bool,
        check_clearance: bool,
    ) -> Option<(Contact, Option<u64>)> {
        let mut best: Option<(Contact, bool)> = None;
        let mut disturbed = false;
        self.nearby(p, V::ZERO, |b| {
            let c = b.contact(p, self.half, self.radius);
            disturbed |= check_clearance && c.gap < -SKIN;
            if c.gap.abs() <= SKIN
                && (self.walkable(c.normal)
                    || continuing
                        && c.normal.y > 0.
                        && self.walkable(b.upward_face(self.foot(p, c))))
                && best.is_none_or(|(old, _)| (-c.normal.y, c.id) < (-old.normal.y, old.id))
            {
                best = Some((
                    c,
                    !character || b.broad_face(c.normal, self.radius.min(2500.)),
                ));
            }
        });
        if disturbed {
            return None;
        }
        let (c, broad) = best?;
        let tread = if broad {
            Some(c.id)
        } else {
            self.transfer(p, c)
        };
        Some((c, tread))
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
    pub(super) fn foot(&self, p: V, c: Contact) -> V {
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
        if !self.walkable(self.upward_face(end, foot))
            || (!self.walkable(foot.normal) && self.transfer(end, foot).is_none())
        {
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
// A rising character already has its launch velocity. Resolve only the
// remaining inward speed against a lip, without redirecting it upward.
fn clear_lip(v: V, n: V) -> V {
    let side = horizontal(n);
    let closing = -v.dot(n);
    if closing > 0. && side.length_squared() > 0. {
        v + side * (closing / side.length_squared())
    } else {
        v
    }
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
            step: b.step as f64,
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
        let previous = b.lift;
        b.lift = 0;
        if b.kind == SPHERE || b.step == 0 || desired.y > 0 || !b.is_supported() {
            return self.move_on_surfaces(start, desired, b);
        }
        let mut base = start;
        let q = self.query(b);
        if previous > 0 {
            base.y = base.y.saturating_sub(previous);
            // Re-establish the actual supporting pose under the path after
            // edits. Losing the run must not teleport the mover downward.
            let contact = q.support(point(base), b.kind == ON_STEP_EDGE, true, true);
            if contact.and_then(|(_, t)| t) != b.tread()
                || self.approach(base, b) != previous
                // Test the same segment outward from the rounded pose.
                // A unit of normal tolerance is not a unit of Y travel
                // against an almost vertical edge.
                || q.cast(point(base), UP * previous as f64).is_some()
            {
                return self.move_on_surfaces(start, desired, b);
            }
        }
        let mut m = self.move_on_surfaces(base, desired, b);
        if !m.body.is_supported() || m.velocity.y != 0 {
            return m;
        }
        // The checked route through the real geometry reaches the lower
        // pose. Only add lift with a clear upward sweep. No lift on a turn.
        let lift = if desired == Velocity::default() {
            previous
        } else {
            self.approach(m.position, m.body)
        };
        if lift > 0 && q.cast(point(m.position), UP * lift as f64).is_none() {
            if let Some(y) = m.position.y.checked_add(lift) {
                m.position.y = y;
                m.body.lift = lift;
            }
        }
        m
    }

    fn move_on_surfaces(&self, start: Position, desired: Velocity, mut b: Body) -> Motion {
        let q = self.query(b);
        b.obstacle = 0;
        b.obstacle_normal = [0; 3];
        let character = b.kind != SPHERE;
        let previous_support = b.tread();
        // Even asleep, revalidate both sides against current local and copied
        // geometry. A replacement may reuse the same number and storage row.
        if b.asleep() && desired == Velocity::default() {
            if let Some((c, Some(tread))) =
                q.support(point(start), b.kind == ON_STEP_EDGE, character, true)
            {
                let unchanged = if q.walkable(c.normal) {
                    c.id == b.support && encode(c.normal) == b.normal
                } else {
                    b.kind == ON_STEP_EDGE
                };
                if unchanged && tread == b.tread {
                    return Motion {
                        position: start,
                        velocity: desired,
                        body: b,
                    };
                }
            }
        }
        let mut p = q.recover(point(start));
        let mut v = vector(desired);
        let across = horizontal(v);
        let support = if character && v.y <= 0. && b.gravity <= 0 {
            q.support(p, b.kind == ON_STEP_EDGE, true, false)
                .and_then(|(c, tread)| tread.map(|_| c))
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
                if lip && q.foot(hit, c).y - q.foot(p, floor).y > b.step as f64 + 1e-5 {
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
            } else if character && v.y > 0. && n.y >= 0. {
                v = clear_lip(v, n);
                delta = clear_lip(delta, n);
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
                // Do not pull a departing foot around the rim of a cliff,
                // even while its radial normal is still shallow.
                // At time zero on a walkable normal there is no drop or
                // change of mode. The final stance check covers this pose.
                if (t > 0. || !q.walkable(c.normal))
                    && matches!(
                        q.support(p + down * t, true, true, false),
                        Some((_, Some(_)))
                    )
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
        let stance = q.support(
            point(end),
            stepping || walking && b.kind == ON_STEP_EDGE,
            character,
            false,
        );
        let ground = stance.map(|(c, _)| c).filter(|c| q.walkable(c.normal));
        let tread = stance
            .and_then(|(_, t)| t)
            .filter(|_| !character || desired.y <= 0);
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
        b.tread = tread.unwrap_or(0);
        if character {
            b.kind = match (tread, ground) {
                (None, _) => UNSUPPORTED,
                (Some(_), None) => ON_STEP_EDGE,
                _ => CAPSULE,
            };
        }
        let speed = Velocity::new(v.x.round() as i32, v.y.round() as i32, v.z.round() as i32);
        b.rest = if tread.is_some()
            && previous_support.is_none_or(|id| id == b.tread)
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
