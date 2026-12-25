//! Fixed-point offsets: 1/256 of an engine unit in an `i64`.
//!
//! Integer sums do not depend on the order of their terms, which float sums
//! do. Each push is rounded once, on its own, and then only added. A tick's
//! offsets are below 2^17 units, so the sums are nowhere near overflow.

pub(crate) type Fixed3 = [i64; 3];

const ONE: f32 = 256.0;

#[inline]
pub(crate) fn from_units(v: [i32; 3]) -> Fixed3 {
    v.map(|c| i64::from(c) << 8)
}

/// Nearest fixed-point value; halves round away from zero, so
/// `to_fixed(-v) == -to_fixed(v)`.
#[inline]
pub(crate) fn to_fixed(v: [f32; 3]) -> Fixed3 {
    v.map(|c| (c * ONE).round() as i64)
}

#[inline]
pub(crate) fn to_f32(v: Fixed3) -> [f32; 3] {
    v.map(|c| c as f32 / ONE)
}

/// Nearest whole unit, halves away from zero.
#[inline]
pub(crate) fn round_to_units(v: i64) -> i64 {
    (v.abs() + 128) / 256 * v.signum()
}

#[inline]
pub(crate) fn add(a: Fixed3, b: Fixed3) -> Fixed3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub(crate) fn sub(a: Fixed3, b: Fixed3) -> Fixed3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
