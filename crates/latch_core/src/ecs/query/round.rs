//! A ball or an upright capsule with its exact ray and distance tests.

use super::bounds::Bounds;
use super::leaf::Leaf;
use super::Ray;
use crate::Key;

const STEPS: i64 = Ray::STEPS as i64;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Round {
    pub key: Key,
    pub center: [i32; 3],
    pub radius: i32,
    /// Half the length of the straight part, along y; 0 for a ball.
    pub half_segment: i32,
}

impl Leaf for Round {
    fn key(&self) -> Key {
        self.key
    }

    fn center(&self) -> [i32; 3] {
        self.center
    }

    #[inline]
    fn bounds(&self) -> Bounds {
        let r = i64::from(self.radius);
        Bounds::around(self.center, [r, r + i64::from(self.half_segment), r])
    }

    fn first_hit(&self, ray: &Ray, from: i64) -> Option<i64> {
        // Without a size nothing is hit, not even by a ray aimed at its place.
        if self.radius == 0 {
            return None;
        }
        let m: [i64; 3] = std::array::from_fn(|i| ray.from[i] - i64::from(self.center[i]));
        let (d, r, h) = (
            ray.travel,
            i64::from(self.radius),
            i64::from(self.half_segment),
        );
        if h == 0 {
            return enter_ball(m, d, r, from, STEPS);
        }
        // The capsule is a cylinder and a ball at each end.
        let ends = [h, -h].map(|y| enter_ball([m[0], m[1] - y, m[2]], d, r, from, STEPS));
        let side = between(m[1], d[1], h, from)
            .and_then(|(lo, hi)| enter_ball([m[0], 0, m[2]], [d[0], 0, d[2]], r, lo, hi));
        ends.into_iter().chain([side]).flatten().min()
    }

    #[inline]
    fn touches(&self, point: [i32; 3], reach: i32) -> bool {
        let mut m: [i64; 3] =
            std::array::from_fn(|i| i64::from(point[i]) - i64::from(self.center[i]));
        let h = i64::from(self.half_segment);
        m[1] -= m[1].clamp(-h, h);
        let most = i128::from(self.radius) + i128::from(reach);
        m.iter()
            .map(|&a| i128::from(a) * i128::from(a))
            .sum::<i128>()
            <= most * most
    }
}

/// First step in `lo..=hi` at which `m + d * step / STEPS` is within `r` of
/// zero. Exact: nothing is divided but to find the nearest step.
fn enter_ball(m: [i64; 3], d: [i64; 3], r: i64, lo: i64, hi: i64) -> Option<i64> {
    if lo > hi {
        return None;
    }
    let dot = |a: [i64; 3], b: [i64; 3]| -> i128 {
        (0..3).map(|i| i128::from(a[i]) * i128::from(b[i])).sum()
    };
    let most = (i128::from(r) * i128::from(STEPS)).unsigned_abs().pow(2);
    // Each part is below 2^63, so three squares fit 128 bits.
    let inside = |step: i64| {
        let part =
            |i: usize| i128::from(m[i]) * i128::from(STEPS) + i128::from(d[i]) * i128::from(step);
        (0..3).map(|i| part(i).unsigned_abs().pow(2)).sum::<u128>() <= most
    };
    let speed = dot(d, d);
    let nearest = if speed == 0 {
        lo
    } else {
        let at = (-dot(m, d) * i128::from(STEPS) + speed / 2).div_euclid(speed);
        at.clamp(i128::from(lo), i128::from(hi)) as i64
    };
    if !inside(nearest) {
        return None;
    }
    // The steps inside are one run that holds `nearest`.
    let (mut outside, mut within) = (lo - 1, nearest);
    while within - outside > 1 {
        let middle = outside + (within - outside) / 2;
        if inside(middle) {
            within = middle;
        } else {
            outside = middle;
        }
    }
    Some(within)
}

/// Steps from `from` on at which `|m + d * step / STEPS| <= h`.
fn between(m: i64, d: i64, h: i64, from: i64) -> Option<(i64, i64)> {
    if d == 0 {
        return (m.abs() <= h).then_some((from, STEPS));
    }
    // Mirrored so that it moves up.
    let (m, d) = (i128::from(m * d.signum()), i128::from(d.abs()));
    let (h, steps) = (i128::from(h), i128::from(STEPS));
    let first = -((h + m) * steps).div_euclid(d);
    let last = ((h - m) * steps).div_euclid(d);
    let (lo, hi) = (first.max(i128::from(from)), last.min(steps));
    (lo <= hi).then_some((lo as i64, hi as i64))
}
