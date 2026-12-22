//! A contact normal for two grains whose centres coincide.

use crate::fixed::{unit, Fixed3, UNIT};

/// Fixed unit vector chosen by a hash of the pair, pointing from `b` to `a`
/// (so the two grains get opposite normals and move apart).
pub(crate) fn fallback_normal(a: u64, b: u64) -> Fixed3 {
    let (lo, hi) = (a.min(b), a.max(b));
    let mut h = (lo.rotate_left(32) ^ hi).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 29;
    // Odd numbers from -65,535 to 65,535, so the vector is never zero.
    let component = |shift: u32| 2 * ((h >> shift) & 0xFFFF) as i64 - 0xFFFF;
    let n = unit([component(0), component(16), component(32)]).unwrap_or([UNIT, 0, 0]);
    if a < b { n } else { n.map(|c| -c) }
}
