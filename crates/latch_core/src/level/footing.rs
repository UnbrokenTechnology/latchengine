//! A round foot can touch the outer edge of a horizontal surface with a
//! nearly horizontal normal. Check real surfaces on both sides of that edge.
use super::{
    geometry::{Bounds, Contact, Solid, FACE_TOLERANCE},
    motion::Query,
};
use glam::DVec3;

const UP: DVec3 = DVec3::Y;
const ROUNDING_UNIT: f64 = 1.; // 10 micrometres
const PATCH_DEPTH: f64 = 5000.; // 5 cm
const PATCH_HALF_WIDTH: f64 = 4000.; // 4 cm
pub(super) const MINIMUM_HALF_SPAN: f64 = 2500.; // 2.5 cm

impl Query<'_> {
    // Collect once even if a patch spans thousands of fragments. Sort
    // by start distance so each fragment is consumed at most once.
    fn covered_strip(
        &self,
        start: DVec3,
        direction: DVec3,
        depth: f64,
        half_width: DVec3,
        lowest: f64,
        highest: f64,
    ) -> Option<u64> {
        let end = start + direction * depth;
        let area = Bounds {
            lo: start.min(end).with_y(lowest) - DVec3::ONE - half_width.abs(),
            hi: start.max(end).with_y(highest) + DVec3::ONE + half_width.abs(),
        };
        let mut intervals = Vec::new();
        let mut collect = |solid: &Solid| {
            if let Some((first, last)) =
                solid.top_interval(start, direction, half_width, lowest, highest, self.limit)
            {
                intervals.push((first, last, solid.id()));
            }
        };
        self.scene.level.visit(area, &mut collect);
        if let Some(copies) = self.scene.copies {
            copies.visit(area, collect);
        }
        intervals.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));
        let mut remaining = intervals.into_iter().peekable();
        let mut covered = 0.;
        loop {
            // Extend as far as possible and break ties by stable solid ID.
            let mut next = covered;
            let mut owner = u64::MAX;
            while let Some((_, last, id)) = remaining
                .next_if(|&(first, _, _)| first <= covered + ROUNDING_UNIT + FACE_TOLERANCE)
            {
                if last > next || last == next && id < owner {
                    next = last;
                    owner = id;
                }
            }
            if next >= depth - ROUNDING_UNIT {
                return Some(owner);
            }
            if next <= covered {
                return None;
            }
            covered = next;
        }
    }

    pub(super) fn transfer(&self, position: DVec3, contact: Contact) -> Option<u64> {
        if self.step <= 0. || contact.normal.y <= 0. {
            return None;
        }
        let lip = self.foot(position, contact);
        let outward = contact.normal.with_y(0.).try_normalize().or_else(|| {
            // On the centre of a narrow kerb, check across its short axis.
            let mut axis = None;
            self.nearby(position, DVec3::ZERO, |solid| {
                if solid.id() == contact.id {
                    axis = solid.narrow_direction().with_y(0.).try_normalize();
                }
            });
            axis
        })?;
        let depth = self.radius.min(PATCH_DEPTH);
        let half_width = UP.cross(outward) * self.radius.min(PATCH_HALF_WIDTH);
        // Require a connected strip on both sides. A narrow kerb can share
        // a patch with adjacent paving when crossed in either direction.
        let lowest = lip.y - self.step - FACE_TOLERANCE;
        let upper_minimum = lip.y - depth.min(self.step);
        // Most steps have a single horizontal box on each side. One
        // traversal certifies both rectangles, including their interiors.
        let reach = outward * depth;
        let half_reach = reach * 0.5;
        let span = half_reach.abs() + half_width.abs();
        let extent = reach.abs() + half_width.abs() + DVec3::ONE;
        let area = Bounds {
            lo: (lip - extent).with_y(lowest),
            hi: lip + extent,
        };
        let mut upper_owner: Option<u64> = None;
        let mut lower_covered = false;
        let mut visit = |solid: &Solid| {
            if !(lowest..=lip.y + ROUNDING_UNIT).contains(&solid.bounds.hi.y) {
                return;
            }
            if solid.bounds.hi.y >= upper_minimum && solid.covers_top(lip - half_reach, span) {
                upper_owner = Some(upper_owner.map_or(solid.id(), |id| id.min(solid.id())));
            }
            lower_covered |= solid.covers_top(lip + half_reach, span);
        };
        self.scene.level.visit(area, &mut visit);
        if let Some(copies) = self.scene.copies {
            copies.visit(area, visit);
        }
        if lower_covered && upper_owner.is_some() {
            return upper_owner;
        }
        // Try the two seam directions for split treads. A partial patch
        // or a hole between strips cannot certify the transfer.
        let patch = |sign: f64, minimum_height: f64| {
            self.covered_strip(
                lip,
                outward * sign,
                depth,
                half_width,
                minimum_height,
                lip.y + ROUNDING_UNIT,
            )
            .or_else(|| {
                self.covered_strip(
                    lip + half_reach * sign - half_width,
                    half_width.normalize(),
                    2. * half_width.length(),
                    half_reach,
                    minimum_height,
                    lip.y + ROUNDING_UNIT,
                )
            })
        };
        if !lower_covered {
            patch(1., lowest)?;
        }
        if let Some(id) = upper_owner.or_else(|| patch(-1., upper_minimum)) {
            return Some(id);
        }
        patch(-1., lowest)?;
        patch(1., upper_minimum)
    }
}
