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

/// A velocity as whole units and what is left over, for storing: the units
/// are the nearest (halves away from zero, as everywhere), the rest is in
/// `-128..=128`. `+128` happens only below a negative whole, so it is stored
/// as `-128` and told apart by the sign of the whole: nothing is lost and
/// `split(-v)` is the mirror of `split(v)`. Past the i16 range the velocity
/// is cut off and nothing is left over.
#[inline]
pub(crate) fn split(total: i64) -> (i16, i8) {
    let units = round_to_units(total);
    if units < i64::from(i16::MIN) || units > i64::from(i16::MAX) {
        return (units.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16, 0);
    }
    let left = total - (units << 8);
    (units as i16, if left == 128 { -128 } else { left as i8 })
}

/// The left-over part that `split` stored with `vel`.
#[inline]
pub(crate) fn remainder(vel: i16, frac: i8) -> i64 {
    if frac == -128 && vel < 0 {
        128
    } else {
        i64::from(frac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_a_velocity_loses_nothing_and_mirrors() {
        for total in -70_000..=70_000_i64 {
            let (vel, frac) = split(total);
            assert_eq!(i64::from(vel) * 256 + remainder(vel, frac), total);
            let motion = crate::collision::GrainMotion { vel: [vel, 0, 0], frac: [frac, 0, 0], ..Default::default() };
            assert_eq!(i64::from(motion.exact_velocity()[0]), total);
            assert_eq!(i64::from(vel), round_to_units(total));
            let (mirrored, other) = split(-total);
            assert_eq!((mirrored, remainder(mirrored, other)), (-vel, -remainder(vel, frac)));
        }
    }

    #[test]
    fn a_velocity_past_the_stored_range_keeps_no_remainder() {
        assert_eq!(split((i64::from(i16::MAX) << 8) + 127), (i16::MAX, 127));
        assert_eq!(split((i64::from(i16::MAX) << 8) + 128), (i16::MAX, 0));
        assert_eq!(split((i64::from(i16::MIN) << 8) - 128), (i16::MIN, 0));
        assert_eq!(split(i64::from(i32::MIN)), (i16::MIN, 0));
    }
}
