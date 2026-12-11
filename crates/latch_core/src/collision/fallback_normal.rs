//! A contact normal for two grains whose centres coincide.

/// Fixed unit vector chosen by a hash of the pair, pointing from `b` to `a`
/// (so the two grains get opposite normals and move apart).
pub(crate) fn fallback_normal(a: u32, b: u32) -> [f32; 3] {
    let (lo, hi) = (a.min(b), a.max(b));
    let mut h = (u64::from(lo) << 32 | u64::from(hi)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 29;
    let component = |shift: u32| ((h >> shift) & 0xFFFF) as f32 / 32_767.5 - 1.0;
    let v = [component(0), component(16), component(32)];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-3);
    let sign = if a < b { 1.0 } else { -1.0 };
    v.map(|c| c * sign / len)
}
