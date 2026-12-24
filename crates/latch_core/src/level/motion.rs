use super::{
    footing::MINIMUM_HALF_SPAN,
    geometry::{Bounds, Contact, Solid, FACE_TOLERANCE},
    index::Index,
    point, Body, CAPSULE, ONE, ON_STEP_EDGE, SLEEP_TICKS, SPHERE, UNSUPPORTED,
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

/// Obstacle number and outward normal of a blocking contact, in
/// [`NORMAL`](super::NORMAL)ths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub body: u64,
    pub normal: [i32; 3],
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

#[derive(Clone, Copy)]
enum SupportCheck {
    Standing,
    Sleeping,
    Descending { from_height: f64 },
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
        position: V,
        continuing: bool,
        character: bool,
        check: SupportCheck,
    ) -> Option<(Contact, Option<u64>)> {
        let mut best: Option<(Contact, bool)> = None;
        let mut disturbed = false;
        self.nearby(position, V::ZERO, |solid| {
            let contact = solid.contact(position, self.half, self.radius);
            disturbed |= matches!(check, SupportCheck::Sleeping) && contact.gap < -SKIN;
            if contact.gap.abs() > SKIN
                || contact.normal.y <= 0.
                || best.is_some_and(|(old, _)| {
                    (-contact.normal.y, contact.id) >= (-old.normal.y, old.id)
                })
            {
                return;
            }
            // While perched, the capsule bottom is already below the
            // platform. Measure the step between actual contact points.
            if let SupportCheck::Descending { from_height } = check {
                if from_height - self.foot(position, contact).y > self.step + FACE_TOLERANCE {
                    return;
                }
            }
            let minimum = self.radius.min(MINIMUM_HALF_SPAN);
            let walkable = self.walkable(contact.normal);
            if walkable && (!character || solid.broad_face(contact.normal, minimum)) {
                best = Some((contact, true));
                return;
            }
            let lip = self.foot(position, contact);
            let top = solid.upward_face(lip);
            if !(walkable || continuing && self.walkable(top)) {
                return;
            }
            // A radial contact within R / sqrt(2) can bear the foot on
            // its own. Following that same rim is different from reaching
            // down to a second rim, which needs the full transition check.
            let same_height = match check {
                SupportCheck::Descending { from_height } => lip.y + SKIN >= from_height,
                _ => true,
            };
            let perch = same_height
                && walkable
                && contact.normal.y >= std::f64::consts::FRAC_1_SQRT_2
                && self.walkable(top)
                && solid.broad_face(top, minimum);
            best = Some((contact, perch));
        });
        if disturbed {
            return None;
        }
        let (contact, can_stand) = best?;
        let tread = if can_stand {
            Some(contact.id)
        } else {
            self.transfer(position, contact)
        };
        Some((contact, tread))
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
        if step > height + FACE_TOLERANCE || step > rise.y + SKIN {
            return None;
        }
        Some(end)
    }
}

fn vector(v: Velocity) -> V {
    V::new(v.x as f64, v.y as f64, v.z as f64)
}
fn encode(normal: V) -> [i32; 3] {
    normal.to_array().map(|a| (a * ONE).round() as i32)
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
            limit: b.slope as f64 / ONE,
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
        let character = b.kind != SPHERE;
        let previous_support = b.tread();
        // Even asleep, revalidate both sides against current local and copied
        // geometry. A replacement may reuse the same number and storage row.
        if b.asleep() && desired == Velocity::default() {
            if let Some((c, Some(tread))) = q.support(
                point(start),
                b.kind == ON_STEP_EDGE,
                character,
                SupportCheck::Sleeping,
            ) {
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
            q.support(p, b.kind == ON_STEP_EDGE, true, SupportCheck::Standing)
                .and_then(|(c, tread)| tread.map(|_| c))
        } else {
            None
        };
        let departure_height = support.map(|floor| q.foot(p, floor).y);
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
                if lip && q.foot(hit, c).y - q.foot(p, floor).y > b.step as f64 + FACE_TOLERANCE {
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
        if let Some(from_height) = departure_height.filter(|_| !stepping && across != V::ZERO) {
            // Only a supported, non-jumping character follows a descending
            // surface. Do not pull a falling character down to a platform.
            let slope = (1. - q.limit * q.limit).max(0.).sqrt() / q.limit;
            let down = -UP * ((across.length() * slope).max(b.step as f64) + SKIN);
            if let Some((t, c)) = q.cast(p, down) {
                // At time zero on a walkable normal there is no drop or
                // change of mode. The final stance check covers this pose.
                if (t > 0. || !q.walkable(c.normal))
                    && matches!(
                        q.support(
                            p + down * t,
                            true,
                            true,
                            SupportCheck::Descending { from_height }
                        ),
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
            SupportCheck::Standing,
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
