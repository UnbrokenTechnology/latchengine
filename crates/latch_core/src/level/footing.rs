//! A round foot can touch the outer edge of a horizontal surface with a
//! nearly horizontal normal. Check real surfaces on both sides of that edge.
use super::{
    geometry::{Bounds, Contact, Solid},
    motion::Query,
};
use glam::DVec3 as V;

const UP: V = V::Y;
const UNIT: f64 = 1.;

impl Query<'_> {
    // Verify contiguous coverage of a strip by the union of finite
    // tops. Each pass extends the covered prefix, independent of tree order.
    fn strip(
        &self,
        start: V,
        direction: V,
        depth: f64,
        side: V,
        low: f64,
        high: f64,
    ) -> Option<u64> {
        let end = start + direction * depth;
        let area = Bounds {
            lo: start.min(end).with_y(low) - V::ONE - side.abs(),
            hi: start.max(end).with_y(high) + V::ONE + side.abs(),
        };
        let mut covered = 0.;
        // Every successful extension consumes at least one distinct top.
        loop {
            let mut next = covered;
            let mut owner = u64::MAX;
            let mut visit = |solid: &Solid| {
                if let Some((a, b)) =
                    solid.top_interval(start, direction, side, low, high, self.limit)
                {
                    // The reconstructed lip can be a few floating-point bits
                    // beyond a one-unit seam after penetration recovery.
                    if a <= covered + UNIT + 1e-5 && (b > next || b == next && solid.id() < owner) {
                        next = b;
                        owner = solid.id();
                    }
                }
            };
            self.scene.level.visit(area, &mut visit);
            if let Some(copies) = self.scene.copies {
                copies.visit(area, visit);
            }
            if next >= depth - UNIT {
                return Some(owner);
            }
            if next <= covered {
                return None;
            }
            covered = next;
        }
    }

    pub(super) fn transfer(&self, p: V, contact: Contact) -> Option<u64> {
        if self.step <= 0. || contact.normal.y <= 0. {
            return None;
        }
        let lip = self.foot(p, contact);
        let out = contact.normal.with_y(0.).try_normalize().or_else(|| {
            // On the centre of a narrow kerb, check across its short axis.
            let mut axis = None;
            self.nearby(p, V::ZERO, |s| {
                if s.id() == contact.id {
                    axis = s.narrow_direction().with_y(0.).try_normalize();
                }
            });
            axis
        })?;
        let depth = self.radius.min(5000.);
        let side = UP.cross(out) * self.radius.min(4000.);
        // Require a connected strip on both sides. A narrow kerb can share
        // a patch with adjacent paving when crossed in either direction.
        let low = lip.y - self.step - 1e-5;
        let near = lip.y - depth.min(self.step);
        // Most steps have a single horizontal box on each side. One
        // traversal certifies both rectangles, including their interiors.
        let reach = out * depth;
        let half = reach * 0.5;
        let span = half.abs() + side.abs();
        let extent = reach.abs() + side.abs() + V::ONE;
        let area = Bounds {
            lo: (lip - extent).with_y(low),
            hi: lip + extent,
        };
        let mut upper: Option<u64> = None;
        let mut lower = false;
        let mut visit = |b: &Solid| {
            if !(low..=lip.y + UNIT).contains(&b.bounds.hi.y) {
                return;
            }
            if b.bounds.hi.y >= near && b.covers_top(lip - half, span) {
                upper = Some(upper.map_or(b.id(), |id| id.min(b.id())));
            }
            lower |= b.covers_top(lip + half, span);
        };
        self.scene.level.visit(area, &mut visit);
        if let Some(copies) = self.scene.copies {
            copies.visit(area, visit);
        }
        if lower && upper.is_some() {
            return upper;
        }
        // Try the two seam directions for split treads. A partial patch
        // or a hole between strips cannot certify the transfer.
        let patch = |sign: f64, min: f64| {
            self.strip(lip, out * sign, depth, side, min, lip.y + UNIT)
                .or_else(|| {
                    self.strip(
                        lip + half * sign - side,
                        side.normalize(),
                        2. * side.length(),
                        half,
                        min,
                        lip.y + UNIT,
                    )
                })
        };
        if !lower {
            patch(1., low)?;
        }
        if let Some(id) = upper.or_else(|| patch(-1., near)) {
            return Some(id);
        }
        patch(-1., low)?;
        patch(1., near)
    }
}
