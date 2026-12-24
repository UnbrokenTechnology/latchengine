//! Small f32 vector helpers for the contact kernel.

#[inline]
pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub(crate) fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub(crate) fn scale(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

/// Integer offset `a - b` as f32 (exact while each axis is below 2^24).
#[inline]
pub(crate) fn offset(a: [i32; 3], b: [i32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| (i64::from(a[k]) - i64::from(b[k])) as f32)
}
