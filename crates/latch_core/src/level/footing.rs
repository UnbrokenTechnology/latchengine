//! A round foot can touch the outer edge of a horizontal surface with a
//! nearly horizontal normal. Check real surfaces on both sides of that edge.
use super::{
    geometry::{Bounds, Contact, Solid, FACE_TOLERANCE},
    motion::Query,
};
use crate::fine::{along_axis, axis, Fine3, FINE};
use crate::fixed::{add, sub};

const ROUNDING_UNIT: i64 = FINE; // 10 micrometres
const PATCH_DEPTH: i64 = 5000 * FINE; // 5 cm
const PATCH_HALF_WIDTH: i64 = 4000 * FINE; // 4 cm
pub(super) const MINIMUM_HALF_SPAN: i64 = 2500 * FINE; // 2.5 cm

fn half_of(v: Fine3) -> Fine3 {
    v.map(|c| c / 2)
}
/// `v` with the height `y`.
fn at_height(v: Fine3, y: i64) -> Fine3 {
    [v[0], y, v[2]]
}

impl Query<'_> {
    // Collect once even if a patch spans thousands of fragments. Sort
    // by start distance so each fragment is consumed at most once.
    fn covered_strip(
        &self,
        start: Fine3,
        direction: [i64; 3],
        depth: i64,
        half_width: Fine3,
        lowest: i64,
        highest: i64,
    ) -> Option<u64> {
        let end = add(start, along_axis(direction, depth));
        let margin = half_width.map(|c| c.abs() + ROUNDING_UNIT);
        let area = Bounds {
            lo: sub(at_height([0, 1, 2].map(|k| start[k].min(end[k])), lowest), margin),
            hi: add(at_height([0, 1, 2].map(|k| start[k].max(end[k])), highest), margin),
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
        intervals.sort_unstable();
        let mut remaining = intervals.into_iter().peekable();
        let mut covered = 0;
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

    pub(super) fn transfer(&self, position: Fine3, contact: Contact) -> Option<u64> {
        if self.step <= 0 || contact.normal[1] <= 0 {
            return None;
        }
        let lip = self.foot(position, contact);
        let outward = axis(at_height(contact.normal, 0)).or_else(|| {
            // On the centre of a narrow kerb, check across its short axis.
            let mut across = None;
            self.nearby(position, [0; 3], |solid| {
                if solid.id() == contact.id {
                    across = axis(at_height(solid.narrow_direction(), 0));
                }
            });
            across
        })?;
        let depth = self.radius.min(PATCH_DEPTH);
        let sideways = [outward[2], 0, -outward[0]];
        let half_span = self.radius.min(PATCH_HALF_WIDTH);
        let half_width = along_axis(sideways, half_span);
        // Require a connected strip on both sides. A narrow kerb can share
        // a patch with adjacent paving when crossed in either direction.
        let lowest = lip[1] - self.step - FACE_TOLERANCE;
        let upper_minimum = lip[1] - depth.min(self.step);
        // Most steps have a single horizontal box on each side. One
        // traversal certifies both rectangles, including their interiors.
        let reach = along_axis(outward, depth);
        let half_reach = half_of(reach);
        let span = [0, 1, 2].map(|k| half_reach[k].abs() + half_width[k].abs());
        let extent = [0, 1, 2].map(|k| reach[k].abs() + half_width[k].abs() + ROUNDING_UNIT);
        let area = Bounds {
            lo: at_height(sub(lip, extent), lowest),
            hi: add(lip, extent),
        };
        let mut upper_owner: Option<u64> = None;
        let mut lower_covered = false;
        let mut visit = |solid: &Solid| {
            if !(lowest..=lip[1] + ROUNDING_UNIT).contains(&solid.bounds.hi[1]) {
                return;
            }
            if solid.bounds.hi[1] >= upper_minimum && solid.covers_top(sub(lip, half_reach), span) {
                upper_owner = Some(upper_owner.map_or(solid.id(), |id| id.min(solid.id())));
            }
            lower_covered |= solid.covers_top(add(lip, half_reach), span);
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
        let patch = |sign: i64, minimum_height: i64| {
            self.covered_strip(
                lip,
                outward.map(|c| c * sign),
                depth,
                half_width,
                minimum_height,
                lip[1] + ROUNDING_UNIT,
            )
            .or_else(|| {
                self.covered_strip(
                    sub(add(lip, half_reach.map(|c| c * sign)), half_width),
                    sideways,
                    2 * half_span,
                    half_reach,
                    minimum_height,
                    lip[1] + ROUNDING_UNIT,
                )
            })
        };
        if !lower_covered {
            patch(1, lowest)?;
        }
        if let Some(id) = upper_owner.or_else(|| patch(-1, upper_minimum)) {
            return Some(id);
        }
        patch(-1, lowest)?;
        patch(1, upper_minimum)
    }
}
