//! Axis-aligned box in whole units, both ends included.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    pub lo: [i32; 3],
    pub hi: [i32; 3],
}

impl Default for Bounds {
    /// Holds nothing; the start of a union.
    fn default() -> Self {
        Self {
            lo: [i32::MAX; 3],
            hi: [i32::MIN; 3],
        }
    }
}

impl Bounds {
    /// What reaches out of the world is cut off: no point is there.
    pub fn around(center: [i32; 3], reach: [i64; 3]) -> Self {
        let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Self {
            lo: std::array::from_fn(|i| clamp(i64::from(center[i]) - reach[i])),
            hi: std::array::from_fn(|i| clamp(i64::from(center[i]) + reach[i])),
        }
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        Self {
            lo: std::array::from_fn(|i| self.lo[i].min(other.lo[i])),
            hi: std::array::from_fn(|i| self.hi[i].max(other.hi[i])),
        }
    }

    /// Is any of it within `reach` of `point` on every axis?
    #[inline]
    pub fn within(&self, point: [i32; 3], reach: i32) -> bool {
        (0..3).all(|i| {
            let (p, r) = (i64::from(point[i]), i64::from(reach));
            i64::from(self.lo[i]) <= p + r && i64::from(self.hi[i]) >= p - r
        })
    }
}
