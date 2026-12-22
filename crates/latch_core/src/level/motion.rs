use super::{
    footing::MINIMUM_HALF_SPAN,
    geometry::{Bounds, Contact, Solid, FACE_TOLERANCE, NO_ANGLE, TOUCHING},
    index::Index,
    point, Body, CAPSULE, NORMAL, ON_STEP_EDGE, SLEEP_TICKS, SPHERE, UNSUPPORTED,
};
use crate::fine::{
    along_axis, axis, length, on_axis, root, share_of, Fine3 as V, AXIS, AXIS_BITS, FINE, FINE_BITS,
};
use crate::fixed::{add, round_shift, round_shift_wide, sub};
use crate::{Position, Velocity};

// Half a unit of rounding on three coordinates is at most sqrt(3)/2.
const SKIN: i64 = FINE;
const MAX_SLIDES: usize = 12;
/// Farther than the world is wide: no tick moves a body more.
const FARTHEST: i64 = 1 << (FINE_BITS + 32);
/// 1 / sqrt(2).
const DIAGONAL: i64 = 815_238_614_083_298_888;

/// An immutable view of the level for any number of independent movements.
pub struct Scene<'a> {
    pub(super) level: &'a Index,
    pub(super) copies: Option<&'a Index>,
}

/// Obstacle number and outward normal (in [`NORMAL`]ths) of a blocking contact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub body: u64,
    pub normal: [i32; 3],
}

/// Keep the returned body for the next tick, including its rest and stair state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub(super) step: i64,
    pub(super) scene: &'a Scene<'a>,
    half: i64,
    pub(super) radius: i64,
    /// Least upward part of a walkable normal, in 2^60ths.
    pub(super) limit: i64,
}

#[derive(Clone, Copy)]
enum SupportCheck {
    Standing,
    Sleeping,
    Descending { from_height: i64 },
}

impl Query<'_> {
    pub(super) fn nearby(&self, p: V, d: V, mut visit: impl FnMut(&Solid)) {
        let side = self.radius + SKIN;
        let extent = [side, side + self.half, side];
        let area = Bounds {
            lo: [0, 1, 2].map(|k| p[k] + d[k].min(0) - extent[k]),
            hi: [0, 1, 2].map(|k| p[k] + d[k].max(0) + extent[k]),
        };
        self.scene.level.visit(area, &mut visit);
        if let Some(copies) = self.scene.copies {
            copies.visit(area, visit);
        }
    }
    fn walkable(&self, n: V) -> bool {
        n[1] > 0 && n[1] + NO_ANGLE >= self.limit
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
        self.nearby(position, [0; 3], |solid| {
            let contact = solid.contact(position, self.half, self.radius);
            disturbed |= matches!(check, SupportCheck::Sleeping) && contact.gap < -SKIN;
            if contact.gap.abs() > SKIN
                || contact.normal[1] <= 0
                || best.is_some_and(|(old, _)| {
                    (-contact.normal[1], contact.id) >= (-old.normal[1], old.id)
                })
            {
                return;
            }
            // While perched, the capsule bottom is already below the
            // platform. Measure the step between actual contact points.
            if let SupportCheck::Descending { from_height } = check {
                if from_height - self.foot(position, contact)[1] > self.step + FACE_TOLERANCE {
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
                SupportCheck::Descending { from_height } => lip[1] + SKIN >= from_height,
                _ => true,
            };
            let perch = same_height
                && walkable
                && contact.normal[1] >= DIAGONAL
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
            self.nearby(p, [0; 3], |b| {
                let c = b.contact(p, self.half, self.radius);
                if c.gap < -TOUCHING && worst.is_none_or(|old| (c.gap, c.id) < (old.gap, old.id)) {
                    worst = Some(c)
                }
            });
            let Some(c) = worst else { break };
            p = sub(p, along_axis(c.normal, c.gap));
        }
        p
    }
    fn cast(&self, p: V, d: V) -> Option<(i64, Contact)> {
        let mut best: Option<(i64, Contact)> = None;
        self.nearby(p, d, |b| {
            if let Some((t, c)) = b.cast(p, d, self.half, self.radius) {
                if best.is_none_or(|(time, old)| {
                    (t, -c.normal[1], c.id) < (time, -old.normal[1], old.id)
                }) {
                    best = Some((t, c))
                }
            }
        });
        best
    }
    pub(super) fn foot(&self, p: V, c: Contact) -> V {
        sub(down(p, self.half), along_axis(c.normal, self.radius + c.gap))
    }

    fn upward_face(&self, p: V, c: Contact) -> V {
        let mut found = [0; 3];
        self.nearby(p, [0; 3], |b| {
            if b.id() == c.id {
                found = b.upward_face(self.foot(p, c));
            }
        });
        found
    }

    // Check exactly the requested path. On a rounded edge the centre can
    // still be below the tread. Compare the two actual surface heights.
    fn stair(&self, p: V, across: V, height: i64, floor: Contact) -> Option<V> {
        let up = height + SKIN;
        let rise = share_of(up, self.cast(p, [0, up, 0]).map_or(AXIS, |hit| hit.0));
        let above = down(p, -rise);
        if rise <= SKIN || self.cast(above, across).is_some() {
            return None;
        }
        let high = add(above, across);
        let (t, foot) = self.cast(high, [0, -rise, 0])?;
        let end = down(high, share_of(rise, t));
        if !self.walkable(self.upward_face(end, foot))
            || (!self.walkable(foot.normal) && self.transfer(end, foot).is_none())
        {
            return None;
        }
        let step = self.foot(end, foot)[1] - self.foot(p, floor)[1];
        if step > height + FACE_TOLERANCE || step > rise + SKIN {
            return None;
        }
        Some(end)
    }
}

fn vector(v: Velocity) -> V {
    [v.x, v.y, v.z].map(|c| i64::from(c) << FINE_BITS)
}
/// The nearest whole unit within the range of a position or velocity.
fn whole(c: i64) -> i32 {
    round_shift(c, FINE_BITS).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}
/// A normal as stored, in [`NORMAL`]ths.
fn encode(normal: V) -> [i32; 3] {
    normal.map(|a| round_shift_wide(i128::from(a) * i128::from(NORMAL), AXIS_BITS) as i32)
}
fn down(p: V, by: i64) -> V {
    [p[0], p[1] - by, p[2]]
}
fn horizontal(v: V) -> V {
    [v[0], 0, v[2]]
}
/// `num / den` of two lengths or cosines, times the length `far`.
fn by_ratio(far: i64, num: i64, den: i64) -> i64 {
    let farthest = i128::from(FARTHEST);
    (i128::from(far) * i128::from(num) / i128::from(den)).clamp(-farthest, farthest) as i64
}
fn tangent(across: V, n: V) -> V {
    down(across, by_ratio(on_axis(across, n), AXIS, n[1]))
}
// A rising character already has its launch velocity. Resolve only the
// remaining inward speed against a lip, without redirecting it upward.
fn clear_lip(v: V, n: V) -> V {
    let side = horizontal(n);
    let closing = -on_axis(v, n);
    match axis(side) {
        Some(out) if closing > 0 => add(v, along_axis(out, by_ratio(closing, AXIS, length(side)))),
        _ => v,
    }
}
fn slide(v: V, n: V) -> V {
    sub(v, along_axis(n, on_axis(v, n).min(0)))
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
            step: i64::from(b.step) << FINE_BITS,
            half: i64::from(b.half_segment) << FINE_BITS,
            radius: i64::from(b.radius) << FINE_BITS,
            limit: ((i128::from(b.slope) << AXIS_BITS) / i128::from(NORMAL)) as i64,
        }
    }

    /// First hit along one tick of straight travel, without gravity or sliding.
    /// The moment is in 2^60ths of the tick ([`WHOLE`](super::geometry::WHOLE)).
    pub fn sweep(&self, start: Position, travel: Velocity, body: Body) -> Option<(i64, Contact)> {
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
        let support = if character && v[1] <= 0 && b.gravity <= 0 {
            q.support(p, b.kind == ON_STEP_EDGE, true, SupportCheck::Standing)
                .and_then(|(c, tread)| tread.map(|_| c))
        } else {
            None
        };
        let departure_height = support.map(|floor| q.foot(p, floor)[1]);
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
            v[1] += i64::from(b.gravity) << FINE_BITS;
            v
        };
        let mut hit_obstacle = false;
        for pass in 0..MAX_SLIDES {
            if length(delta) <= TOUCHING {
                break;
            }
            let Some((time, c)) = q.cast(p, delta) else {
                p = add(p, delta);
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
                support.filter(|_| pass == 0 && c.normal[1] >= 0 && on_axis(across, c.normal) < 0)
            {
                let hit = add(p, along_axis(delta, time));
                let face = q.upward_face(hit, c);
                // A shallow lip can give a walkable radial normal even
                // when the tread is higher than the configured step.
                let lip = c.normal[1] > 0
                    && q.walkable(face)
                    && on_axis(face, c.normal) < AXIS - NO_ANGLE;
                if lip && q.foot(hit, c)[1] - q.foot(p, floor)[1] > q.step + FACE_TOLERANCE {
                    walkable = false;
                } else if b.step > 0 && !walkable && (lip || c.normal[1] == 0) {
                    if let Some(end) = q.stair(p, across, q.step, floor) {
                        stepping = true;
                        p = end;
                        v = across;
                        break;
                    }
                }
            }
            let travelled = along_axis(delta, time);
            p = add(p, travelled);
            delta = sub(delta, travelled);
            let n = c.normal;
            if character && walkable && v[1] <= 0 {
                // Keep the controller's horizontal speed on changing grades.
                v = horizontal(v);
                delta = tangent(horizontal(delta), n);
            } else if character && v[1] > 0 && n[1] >= 0 {
                v = clear_lip(v, n);
                delta = clear_lip(delta, n);
            } else if walking && n[1] >= 0 && !walkable {
                let side = axis(horizontal(n)).unwrap_or_default();
                delta = slide(delta, side);
                v = slide(v, side);
            } else {
                v = slide(v, n);
                delta = slide(delta, n);
            }
        }
        if let Some(from_height) = departure_height.filter(|_| !stepping && across != [0; 3]) {
            // Only a supported, non-jumping character follows a descending
            // surface. Do not pull a falling character down to a platform.
            let level = root((1 << (2 * AXIS_BITS)) - i128::from(q.limit).pow(2));
            let drop = by_ratio(length(across), level, q.limit).max(q.step) + SKIN;
            if let Some((t, c)) = q.cast(p, [0, -drop, 0]) {
                let landing = down(p, share_of(drop, t));
                // At time zero on a walkable normal there is no drop or
                // change of mode. The final stance check covers this pose.
                if (t > 0 || !q.walkable(c.normal))
                    && matches!(
                        q.support(
                            landing,
                            true,
                            true,
                            SupportCheck::Descending { from_height }
                        ),
                        Some((_, Some(_)))
                    )
                {
                    stepping = !q.walkable(c.normal);
                    p = landing;
                }
            }
        }
        let end = Position {
            x: whole(p[0]),
            y: whole(p[1]),
            z: whole(p[2]),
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
            if character && v[1] <= 0 {
                v[1] = 0;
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
        let speed = Velocity::new(whole(v[0]), whole(v[1]), whole(v[2]));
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
