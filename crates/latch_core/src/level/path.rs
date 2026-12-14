//! Experiment: anticipate a regular sequence of parallel edges. Limit the
//! search to a neighbourhood reproducible across owned and copied solids.
use super::{
    geometry::{Bounds, Solid},
    motion::Scene,
    point, Body,
};
use crate::Position;
use glam::DVec3 as V;

#[derive(Clone, Copy, Default)]
struct Top {
    middle: V,
    axis: V,
    width: f64,
    depth: f64,
}

impl Top {
    fn read(b: &Solid) -> Option<Self> {
        if b.axes.y_axis != V::Y || b.half.x == b.half.z {
            return None;
        }
        let axis = b.narrow_direction();
        Some(Self {
            middle: b.center.with_y(b.bounds.hi.y),
            axis,
            width: 2. * b.half.x.max(b.half.z),
            depth: 2. * b.half.x.min(b.half.z),
        })
    }

    // Require contiguous tops, including their lateral boundaries.
    fn offset(self, other: Self, forward: V) -> Option<i32> {
        if other.depth != self.depth
            || other.width != self.width
            || forward.dot(other.axis).abs() < 1. - 1e-9
        {
            return None;
        }
        let delta = (other.middle - self.middle).with_y(0.);
        let steps = (delta.dot(forward) / self.depth).round();
        if (delta - forward * steps * self.depth).length() > 1. {
            return None;
        }
        Some(steps as i32)
    }

    fn rise(self, tops: &[Self], forward: V) -> Option<f64> {
        let mut neighbours = [None; 4];
        for &other in tops {
            if let Some(offset) = self.offset(other, forward) {
                let i = match offset {
                    -2 => 0,
                    -1 => 1,
                    1 => 2,
                    2 => 3,
                    _ => continue,
                };
                if neighbours[i]
                    .replace((other.middle.y - self.middle.y) / offset as f64)
                    .is_some()
                {
                    return None;
                }
            }
        }
        let mut result = None;
        for pair in neighbours.windows(2) {
            if let [Some(a), Some(b)] = pair {
                if *a > 0. && (a - b).abs() < 1e-5 {
                    if result.is_some_and(|r: f64| (r - a).abs() > 1e-5) {
                        return None;
                    }
                    result = Some(*a);
                }
            }
        }
        result
    }
}

impl Scene<'_> {
    pub(super) fn approach(&self, center: Position, body: Body) -> i32 {
        let radius = body.radius as f64;
        let limit = body.step as f64;
        let foot = point(center) - V::Y * (radius + body.half_segment as f64);
        let span = V::new(6. * radius, 3. * limit, 6. * radius);
        let area = Bounds {
            lo: foot - span,
            hi: foot + span,
        };
        let mut tops = [Top::default(); 24];
        let mut n = 0;
        let mut collect = |b: &Solid| {
            if let Some(t) = Top::read(b) {
                if t.depth <= 2. * radius
                    && t.width > 2. * radius
                    && (t.middle.y - foot.y).abs() <= span.y
                {
                    if n < tops.len() {
                        tops[n] = t;
                    }
                    n += 1;
                }
            }
        };
        self.level.visit(area, &mut collect);
        if let Some(copies) = self.copies {
            copies.visit(area, collect);
        }
        if n > tops.len() || n < 3 {
            return 0;
        }
        let tops = &tops[..n];
        let mut lift = 0_f64;
        let mut run: Option<V> = None;
        for &t in tops {
            let delta = foot - t.middle;
            if delta.y >= 0. || -delta.y > limit {
                continue;
            }
            let margin = t.width * 0.5 - delta.dot(t.axis.cross(V::Y)).abs();
            if margin <= radius {
                continue;
            }
            let forward = if delta.dot(t.axis) < 0. {
                t.axis
            } else {
                -t.axis
            };
            let s = delta.dot(forward) + t.depth * 0.5;
            if s >= 0. || s < -2. * radius {
                continue;
            }
            let Some(rise) = t.rise(tops, forward) else {
                continue;
            };
            if rise > limit {
                continue;
            }
            // Slightly steeper than the mean grade so each arc can
            // return to contact. Use its tangent only before tangency.
            let grade = 1.10 * rise / t.depth;
            let length = grade.hypot(1.);
            if s >= -radius * grade / length {
                continue;
            }
            let extra = -delta.y + grade * s + radius * (length - 1.);
            if extra <= 0. {
                continue;
            }
            if run.is_some_and(|old| old.dot(forward) < 1. - 1e-9) {
                return 0;
            }
            run = Some(forward);
            lift = lift.max(extra * ((margin - radius) / radius).min(1.));
        }
        lift.round().min(5999.) as i32
    }
}
