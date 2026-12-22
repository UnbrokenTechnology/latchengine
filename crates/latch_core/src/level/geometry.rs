//! Nearest points on a vertical segment and an oriented box. A sphere is a
//! zero length segment.
//!
//! All numbers are whole (see `crate::fine`): lengths and places in 2^24ths of
//! an engine unit, axes, normals and moments of a sweep in 2^60ths. Every
//! result is rounded once, so it is off by a step or two of its last place.
use super::{point, LevelBox};
use crate::fine::{
    along_axis, axis, length, on_axis, share_of, wide_dot, Fine3, AXIS, AXIS_BITS, FINE,
};
use crate::fixed::{add, sub};

/// Steps of a place or length in one engine unit.
pub const UNIT_STEPS: i64 = FINE;
/// Steps of a moment, a cosine or a normal's coordinate in one.
pub const WHOLE: i64 = AXIS;

pub(super) const UP: [i64; 3] = [0, AXIS, 0];

/// What rounding can make of a length that is really zero.
pub(super) const ROUNDING: i64 = 4;
/// Surfaces this near touch (a millionth of a unit).
pub(super) const TOUCHING: i64 = FINE / 1_000_000;
/// One tenth of a nanometre, for reconstructing points on a box face.
pub(super) const FACE_TOLERANCE: i64 = FINE / 100_000;
/// A cosine this small is rounding.
pub(super) const NO_ANGLE: i64 = AXIS / 1_000_000_000;
/// The least that a surface faces up and still has a height at a place
/// (0.00006 degrees from vertical). Heights along it fit in the range.
const STEEPEST: i64 = AXIS >> 20;

/// Places in 2^24ths of a unit ([`UNIT_STEPS`]).
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub lo: [i64; 3],
    pub hi: [i64; 3],
}
impl Bounds {
    #[inline]
    pub fn overlaps(self, b: Self) -> bool {
        (0..3).all(|k| self.lo[k] <= b.hi[k] && self.hi[k] >= b.lo[k])
    }
    pub fn include(self, b: Self) -> Self {
        Self {
            lo: [0, 1, 2].map(|k| self.lo[k].min(b.lo[k])),
            hi: [0, 1, 2].map(|k| self.hi[k].max(b.hi[k])),
        }
    }
}

pub struct Solid {
    pub(super) id: u64,
    pub(super) bounds: Bounds,
    pub(super) center: Fine3,
    /// The box's own x, y and z axes in the world.
    pub(super) axes: [[i64; 3]; 3],
    /// The world's x, y and z axes in the box.
    local: [[i64; 3]; 3],
    /// Not turned at all: its own axes are the world's.
    upright: bool,
    pub(super) half: Fine3,
}

/// The nearest points of a mover and a solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    pub id: u64,
    /// Distance of the surfaces in 2^24ths of a unit, negative if they overlap.
    pub gap: i64,
    /// Outward normal of the solid in 2^60ths.
    pub normal: [i64; 3],
}

/// World axes of a box turned by the quaternion `q` (x, y, z, w). Exact up to
/// the last place: the squares divide out what `q` lacks to length one.
fn axes([x, y, z, w]: [i32; 4]) -> [[i64; 3]; 3] {
    let [x, y, z, w] = [x, y, z, w].map(i128::from);
    let whole = (x * x + y * y + z * z + w * w).max(1);
    let part = |v: i128| ((v << AXIS_BITS) / whole) as i64;
    [
        [w * w + x * x - y * y - z * z, 2 * (x * y + w * z), 2 * (x * z - w * y)],
        [2 * (x * y - w * z), w * w - x * x + y * y - z * z, 2 * (y * z + w * x)],
        [2 * (x * z + w * y), 2 * (y * z - w * x), w * w - x * x - y * y + z * z],
    ]
    .map(|column| column.map(part))
}

/// `v` given along `axes`: its coordinates along what they are given in.
#[inline]
fn turned(axes: &[[i64; 3]; 3], v: [i64; 3]) -> [i64; 3] {
    [0, 1, 2].map(|k| on_axis(v, [axes[0][k], axes[1][k], axes[2][k]]))
}

impl Solid {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }
    /// Supply a stable, unique obstacle number to break simultaneous contacts.
    pub fn new(id: u64, b: LevelBox) -> Self {
        let center = point(b.center);
        let half = point(b.size).map(|side| side / 2);
        let axes = axes(b.rotation);
        let local = [0, 1, 2].map(|k| [axes[0][k], axes[1][k], axes[2][k]]);
        // Rounded outward.
        let span = local.map(|row| {
            let far = wide_dot(row.map(i64::abs), half);
            ((far + i128::from(AXIS) - 1) >> AXIS_BITS) as i64
        });
        Self {
            id,
            bounds: Bounds { lo: sub(center, span), hi: add(center, span) },
            center,
            axes,
            local,
            upright: axes == [[AXIS, 0, 0], UP, [0, 0, AXIS]],
            half,
        }
    }

    /// The world's `v` along the box's own axes.
    #[inline]
    fn to_local(&self, v: [i64; 3]) -> [i64; 3] {
        if self.upright { v } else { turned(&self.local, v) }
    }
    #[inline]
    fn to_world(&self, v: [i64; 3]) -> [i64; 3] {
        if self.upright { v } else { turned(&self.axes, v) }
    }

    /// Most upward face containing this surface point, including incident
    /// faces at an edge. The normal of a rounded foot can differ from it.
    pub(super) fn upward_face(&self, point: Fine3) -> [i64; 3] {
        let local = self.to_local(sub(point, self.center));
        let mut best = [0; 3];
        for i in 0..3 {
            if (local[i].abs() - self.half[i]).abs() <= FACE_TOLERANCE {
                let face = if local[i] < 0 { self.axes[i].map(|c| -c) } else { self.axes[i] };
                if face[1] > best[1] {
                    best = face;
                }
            }
        }
        best
    }

    // Both corners and every point between them must lie inside the top.
    pub(super) fn covers_top(&self, center: Fine3, half: Fine3) -> bool {
        if self.axes[1] != UP {
            return false;
        }
        let from = self.to_local(sub(center, self.center));
        [0, 2].into_iter().all(|k| {
            let extent = on_axis(half, self.axes[k].map(i64::abs));
            from[k].abs() + extent <= self.half[k] + FACE_TOLERANCE
        })
    }
    // Clip both sides of a strip to the upward face and the allowed heights.
    // On a slope the height varies linearly with distance along the strip.
    pub(super) fn top_interval(
        &self,
        start: Fine3,
        direction: [i64; 3],
        half_width: Fine3,
        lowest: i64,
        highest: i64,
        minimum_up: i64,
    ) -> Option<(i64, i64)> {
        // Farther than any height or place.
        const FAR: i128 = 1 << 58;
        let local_start = self.to_local(sub(start, self.center));
        let local_direction = self.to_local(direction);
        let up = self.local[1];
        for face in 0..3 {
            if up[face].abs() + NO_ANGLE < minimum_up || up[face].abs() < STEEPEST {
                continue;
            }
            let steep = i128::from(up[face]);
            let mut first = i128::MIN;
            let mut last = i128::MAX;
            // Keep `coordinate` in `min..=max` along the strip; `rate` in 2^60ths.
            let mut clip = |coordinate: i128, rate: i128, min: i64, max: i64| {
                let (min, max) = (i128::from(min), i128::from(max));
                if rate.abs() < i128::from(AXIS / 1_000_000_000_000) {
                    let slack = i128::from(TOUCHING);
                    return coordinate >= min - slack && coordinate <= max + slack;
                }
                let (entry, exit) = (
                    ((min - coordinate) << AXIS_BITS) / rate,
                    ((max - coordinate) << AXIS_BITS) / rate,
                );
                first = first.max(entry.min(exit));
                last = last.min(entry.max(exit));
                first <= last
            };
            // What `up` times a height or slope is, without its lowest bits.
            let rising = |by: i128, k: usize| (i128::from(up[k] >> 20) * by) >> (AXIS_BITS - 20);
            // Intersect the intervals on both long edges of the strip.
            // Convexity guarantees coverage everywhere between them.
            if [half_width.map(|c| -c), half_width].into_iter().all(|offset| {
                let edge_start = add(local_start, self.to_local(offset));
                let to_face = self.half[face] * up[face].signum() - edge_start[face];
                let height_offset = (i128::from(to_face) << AXIS_BITS) / steep;
                if height_offset.abs() > FAR {
                    return false;
                }
                let slope = -(i128::from(local_direction[face]) << AXIS_BITS) / steep;
                clip(i128::from(start[1]) + height_offset, slope, lowest, highest)
                    && (0..3).all(|k| {
                        k == face
                            || clip(
                                i128::from(edge_start[k]) + rising(height_offset, k),
                                i128::from(local_direction[k]) + rising(slope, k),
                                -self.half[k],
                                self.half[k],
                            )
                    })
            }) {
                return Some((first.max(-FAR) as i64, last.min(FAR) as i64));
            }
        }
        None
    }
    pub(super) fn narrow_direction(&self) -> [i64; 3] {
        if self.half[0] <= self.half[2] {
            self.axes[0]
        } else {
            self.axes[2]
        }
    }
    pub(super) fn broad_face(&self, normal: [i64; 3], minimum: i64) -> bool {
        (0..3).any(|k| {
            on_axis(normal, self.axes[k]).abs() > AXIS - AXIS / 1_000_000_000_000
                && self.half[(k + 1) % 3] >= minimum
                && self.half[(k + 2) % 3] >= minimum
        })
    }

    /// Signed surface gap and outward normal. Segment is half the straight
    /// spine length. Position, segment and radius are in 2^24ths of a unit.
    pub fn contact(&self, position: [i64; 3], segment: i64, radius: i64) -> Contact {
        let p = self.to_local(sub(position, self.center));
        let up = self.local[1];
        let delta = closest(p, up, segment, self.half);
        // Off a face, not an edge or corner, there is nothing to work out.
        if let Some(k) = (0..3).find(|&k| delta[k] != 0 && delta[(k + 1) % 3] == 0 && delta[(k + 2) % 3] == 0) {
            let far = delta[k].abs();
            if far > 1 {
                let normal = self.axes[k].map(|c| c * delta[k].signum());
                return Contact { id: self.id, gap: far - radius, normal };
            }
        }
        let far = length(delta);
        if far > 1 {
            let n = delta.map(|c| ((i128::from(c) << AXIS_BITS) / i128::from(far)) as i64);
            return Contact { id: self.id, gap: far - radius, normal: self.to_world(n) };
        }
        // The axis itself intersects the box. The box extruded along the
        // segment has face normals from box faces and edge × segment.
        let mut result = Contact { id: self.id, gap: i64::MIN, normal: [0; 3] };
        let edges = [
            ([0, AXIS, 0], [up[2], 0, -up[0]]),
            ([AXIS, 0, 0], [0, -up[2], up[1]]),
            ([0, 0, AXIS], [-up[1], up[0], 0]),
        ];
        for (face, across) in edges {
            let across = if length(across) > NO_ANGLE { axis(across) } else { None };
            for n in [Some(face), across].into_iter().flatten() {
                let d = on_axis(p, n);
                let gap = d.abs()
                    - on_axis(self.half, n.map(i64::abs))
                    - share_of(segment, on_axis(up, n).abs())
                    - radius;
                if gap > result.gap {
                    result.gap = gap;
                    result.normal = self.to_world(if d < 0 { n.map(|c| -c) } else { n });
                }
            }
        }
        result
    }

    // Each closest point defines a separating plane. The whole box lies
    // behind it, so even a thin box cannot be skipped by this advance.
    /// Sweep along step, returning the moment (in 2^60ths) and contact.
    pub fn cast(
        &self,
        p: [i64; 3],
        step: [i64; 3],
        segment: i64,
        radius: i64,
    ) -> Option<(i64, Contact)> {
        // A shared face plane still separates a mover skimming a flush
        // join from the entire next tile. Reject it before iterating toward
        // its rounded edge, where a near-tangent normal can lift the mover.
        let from = self.to_local(sub(p, self.center));
        let travel = self.to_local(step);
        for i in 0..3 {
            let extent = self.half[i] + share_of(segment, self.local[1][i].abs()) + radius;
            if from[i].abs() >= extent - ROUNDING && from[i].signum() * travel[i] >= -ROUNDING {
                return None;
            }
        }
        let mut t = 0;
        for _ in 0..48 {
            let c = self.contact(add(p, along_axis(step, t)), segment, radius);
            let closing = -on_axis(step, c.normal);
            if closing <= ROUNDING {
                return None;
            }
            if c.gap <= TOUCHING {
                return Some((t, c));
            }
            // Rounded down: a moment too early is safe.
            let next = i128::from(t) + (i128::from(c.gap) << AXIS_BITS) / i128::from(closing);
            if next > i128::from(AXIS + (AXIS >> 33)) {
                return None;
            }
            t = next.min(i128::from(AXIS)) as i64;
        }
        // Conservative stop at the last safe point on grazing approaches.
        Some((t, self.contact(add(p, along_axis(step, t)), segment, radius)))
    }
}

/// From the box of half extents `b` to the nearest point of the segment of
/// half length `h` along the axis `u` through `p`.
fn closest(p: Fine3, u: [i64; 3], h: i64, b: Fine3) -> Fine3 {
    let delta = |v: Fine3| [0, 1, 2].map(|k| v[k] - v[k].clamp(-b[k], b[k]));
    if h == 0 {
        return delta(p);
    }
    if u == UP {
        return delta([p[0], p[1] - p[1].clamp(-h, h), p[2]]);
    }
    // Distance squared is a quadratic between crossings of the six face
    // planes. Minimize it on every interval, including its endpoints.
    let mut cuts = [-h; 8];
    let mut count = 1;
    for i in 0..3 {
        if u[i] == 0 {
            continue;
        }
        for face in [-b[i], b[i]] {
            let t = (i128::from(face - p[i]) << AXIS_BITS) / i128::from(u[i]);
            if t > i128::from(-h) && t < i128::from(h) {
                cuts[count] = t as i64;
                count += 1;
            }
        }
    }
    cuts[count] = h;
    cuts[..=count].sort_unstable();
    let mut best = delta(sub(p, along_axis(u, h)));
    let mut least = wide_dot(best, best);
    for pair in cuts[..=count].windows(2) {
        let mid = pair[0] + (pair[1] - pair[0]) / 2;
        let d = delta(add(p, along_axis(u, mid)));
        if d == [0; 3] {
            return d;
        }
        let slope = [0, 1, 2].map(|k| if d[k] == 0 { 0 } else { u[k] });
        let steep = wide_dot(slope, slope) >> AXIS_BITS;
        let t = if steep == 0 {
            mid
        } else {
            (i128::from(mid) - wide_dot(d, slope) / steep)
                .clamp(i128::from(pair[0]), i128::from(pair[1])) as i64
        };
        let candidate = delta(add(p, along_axis(u, t)));
        let far = wide_dot(candidate, candidate);
        if far < least {
            (best, least) = (candidate, far);
        }
    }
    best
}
