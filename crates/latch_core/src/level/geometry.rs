//! Exact nearest points on a vertical segment and an oriented box. All
//! distances are in native position units. A sphere is a zero length segment.
use super::{point, LevelBox, NORMAL};

use glam::{DMat3, DQuat, DVec3};

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub lo: DVec3,
    pub hi: DVec3,
}
impl Bounds {
    pub fn overlaps(self, b: Self) -> bool {
        self.lo.cmple(b.hi).all() && self.hi.cmpge(b.lo).all()
    }
    pub fn include(self, b: Self) -> Self {
        Self {
            lo: self.lo.min(b.lo),
            hi: self.hi.max(b.hi),
        }
    }
}

// One tenth of a nanometre, for reconstructing points on a box face.
pub(super) const FACE_TOLERANCE: f64 = 1e-5;

pub struct Solid {
    pub(super) id: u64,
    pub(super) bounds: Bounds,
    center: DVec3,
    axes: DMat3,
    half: DVec3,
}
#[derive(Clone, Copy)]
pub struct Contact {
    pub id: u64,
    pub gap: f64,
    pub normal: DVec3,
}

impl Solid {
    /// Centre, orthonormal local axes and half extents in native units.
    pub fn frame(&self) -> (DVec3, DMat3, DVec3) {
        (self.center, self.axes, self.half)
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }
    /// Supply a stable, unique obstacle number to break simultaneous contacts.
    pub fn new(id: u64, b: LevelBox) -> Self {
        let center = point(b.center);
        let half = point(b.size) * 0.5;
        let rotation = DQuat::from_array(b.rotation.map(|a| a as f64 / NORMAL)).normalize();
        let axes = DMat3::from_quat(rotation);
        let span =
            axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z;
        Self {
            id,
            bounds: Bounds {
                lo: center - span,
                hi: center + span,
            },
            center,
            axes,
            half,
        }
    }

    /// Most upward face containing this surface point, including incident
    /// faces at an edge. The normal of a rounded foot can differ from it.
    pub(super) fn upward_face(&self, point: DVec3) -> DVec3 {
        let local = self.axes.transpose() * (point - self.center);
        let mut best = DVec3::ZERO;
        for i in 0..3 {
            if (local[i].abs() - self.half[i]).abs() < 1e-5 {
                let face = self.axes.col(i) * local[i].signum();
                if face.y > best.y {
                    best = face;
                }
            }
        }
        best
    }

    // Both corners and every point between them must lie inside the top.
    pub(super) fn covers_top(&self, center: DVec3, half: DVec3) -> bool {
        if self.axes.y_axis != DVec3::Y {
            return false;
        }
        let to_local = self.axes.transpose();
        let extent = to_local.x_axis.abs() * half.x + to_local.z_axis.abs() * half.z;
        let used = (to_local * (center - self.center)).abs() + extent;
        used.x <= self.half.x + FACE_TOLERANCE && used.z <= self.half.z + FACE_TOLERANCE
    }
    // Clip both sides of a strip to the upward face and the allowed heights.
    // On a slope the height varies linearly with distance along the strip.
    pub(super) fn top_interval(
        &self,
        start: DVec3,
        direction: DVec3,
        half_width: DVec3,
        lowest: f64,
        highest: f64,
        minimum_up: f64,
    ) -> Option<(f64, f64)> {
        let to_local = self.axes.transpose();
        let local_start = to_local * (start - self.center);
        let local_direction = to_local * direction;
        let up = to_local.y_axis;
        for axis in 0..3 {
            if up[axis].abs() + 1e-9 < minimum_up || up[axis].abs() < 1e-9 {
                continue;
            }
            let mut first = f64::NEG_INFINITY;
            let mut last = f64::INFINITY;
            let mut clip = |coordinate: f64, rate: f64, min: f64, max: f64| {
                if rate.abs() < 1e-12 {
                    return coordinate >= min - 1e-6 && coordinate <= max + 1e-6;
                }
                let (entry, exit) = ((min - coordinate) / rate, (max - coordinate) / rate);
                first = first.max(entry.min(exit));
                last = last.min(entry.max(exit));
                first <= last
            };
            // Intersect the intervals on both long edges of the strip.
            // Convexity guarantees coverage everywhere between them.
            if [-half_width, half_width].into_iter().all(|offset| {
                let edge_start = local_start + to_local * offset;
                let height_offset =
                    (self.half[axis] * up[axis].signum() - edge_start[axis]) / up[axis];
                let slope = -local_direction[axis] / up[axis];
                let face_start = edge_start + up * height_offset;
                let face_direction = local_direction + up * slope;
                clip(start.y + height_offset, slope, lowest, highest)
                    && (0..3).all(|other_axis| {
                        other_axis == axis
                            || clip(
                                face_start[other_axis],
                                face_direction[other_axis],
                                -self.half[other_axis],
                                self.half[other_axis],
                            )
                    })
            }) {
                return Some((first, last));
            }
        }
        None
    }
    pub(super) fn narrow_direction(&self) -> DVec3 {
        if self.half.x <= self.half.z {
            self.axes.x_axis
        } else {
            self.axes.z_axis
        }
    }
    pub(super) fn broad_face(&self, normal: DVec3, minimum: f64) -> bool {
        let local_normal = self.axes.transpose() * normal;
        (0..3).any(|axis| {
            local_normal[axis].abs() > 1. - 1e-12
                && self.half[(axis + 1) % 3] >= minimum
                && self.half[(axis + 2) % 3] >= minimum
        })
    }

    /// Signed surface gap and outward normal. Segment is half the straight
    /// spine length. Position, segment and radius are in engine units.
    pub fn contact(&self, position: DVec3, segment: f64, radius: f64) -> Contact {
        let local = self.axes.transpose();
        let p = local * (position - self.center);
        let up = local.y_axis;
        let delta = closest(p, up, segment, self.half);
        let length = delta.length();
        if length > 1e-7 {
            return Contact {
                id: self.id,
                gap: length - radius,
                normal: self.axes * (delta / length),
            };
        }
        // The axis itself intersects the box. The box extruded along the
        // segment has face normals from box faces and edge × segment.
        let mut result = Contact {
            id: self.id,
            gap: f64::NEG_INFINITY,
            normal: DVec3::ZERO,
        };
        for a in [DVec3::Y, DVec3::X, DVec3::Z] {
            for n in [a, a.cross(up).normalize_or_zero()] {
                if n == DVec3::ZERO {
                    continue;
                }
                let d = p.dot(n);
                let gap = d.abs() - self.half.dot(n.abs()) - segment * up.dot(n).abs() - radius;
                if gap > result.gap {
                    result.gap = gap;
                    result.normal = self.axes * if d < 0. { -n } else { n };
                }
            }
        }
        result
    }

    // Each closest point defines a separating plane. The whole box lies
    // behind it, so even a thin box cannot be skipped by this advance.
    /// Sweep along step, returning the fraction travelled and contact.
    pub fn cast(&self, p: DVec3, step: DVec3, segment: f64, radius: f64) -> Option<(f64, Contact)> {
        // A shared face plane still separates a mover skimming a flush
        // join from the entire next tile. Reject it before iterating toward
        // its rounded edge, where a near-tangent normal can lift the mover.
        let local = self.axes.transpose();
        let from = local * (p - self.center);
        let travel = local * step;
        let extent = self.half + local.y_axis.abs() * segment + DVec3::splat(radius);
        for i in 0..3 {
            if from[i].abs() >= extent[i] - 1e-7 && from[i].signum() * travel[i] >= -1e-8 {
                return None;
            }
        }
        let mut t = 0.;
        for _ in 0..48 {
            let c = self.contact(p + step * t, segment, radius);
            let closing = -step.dot(c.normal);
            if closing <= 1e-8 {
                return None;
            }
            if c.gap <= 1e-6 {
                return Some((t, c));
            }
            t += c.gap / closing;
            if t > 1. + 1e-10 {
                return None;
            }
            t = t.min(1.);
        }
        // Conservative stop at the last safe point on grazing approaches.
        Some((t, self.contact(p + step * t, segment, radius)))
    }
}

fn closest(p: DVec3, u: DVec3, h: f64, b: DVec3) -> DVec3 {
    let delta = |v: DVec3| v - v.clamp(-b, b);
    if h == 0. {
        return delta(p);
    }
    if u == DVec3::Y {
        let v = p - DVec3::Y * p.y.clamp(-h, h);
        return delta(v);
    }
    // Distance squared is a quadratic between crossings of the six face
    // planes. Minimize it on every interval, including its endpoints.
    let mut cuts = [-h; 8];
    let mut count = 1;
    for i in 0..3 {
        if u[i] == 0. {
            continue;
        }
        for face in [-b[i], b[i]] {
            let t = (face - p[i]) / u[i];
            if t > -h && t < h {
                cuts[count] = t;
                count += 1;
            }
        }
    }
    cuts[count] = h;
    cuts[..=count].sort_unstable_by(f64::total_cmp);
    let mut best = delta(p - u * h);
    for pair in cuts[..=count].windows(2) {
        let mid = (pair[0] + pair[1]) * 0.5;
        let d = delta(p + u * mid);
        if d == DVec3::ZERO {
            return d;
        }
        let slope = DVec3::select(d.cmpne(DVec3::ZERO), u, DVec3::ZERO);
        let denom = slope.length_squared();
        let t = if denom == 0. {
            mid
        } else {
            (mid - d.dot(slope) / denom).clamp(pair[0], pair[1])
        };
        let candidate = delta(p + u * t);
        if candidate.length_squared() < best.length_squared() {
            best = candidate;
        }
    }
    best
}
