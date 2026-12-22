//! The simulation's fixed-point numbers. Every solver computes with these.
//!
//! - A length or offset is 1/256 of an engine unit in an `i64` ([`Fixed3`]).
//! - A unit vector, a moment within the tick or a share is a [`UNIT`]th
//!   (1/2^30) in an `i64`.
//!
//! Integer sums do not depend on the order of their terms and integer products
//! do not depend on the machine. Each result is rounded once, on its own.
//! Rounding is to the nearest value with halves away from zero, so
//! `f(-v) == -f(v)`: two bodies that see the same contact from its two sides
//! get opposite answers.
//!
//! Range: `dot` and what is built on it take offsets below 2^30, which is
//! 4,194,304 units (42 m). A tick moves a grain at most 2^16 units per axis,
//! so two bodies that can meet are closer than their radii plus 2^17 units.

pub(crate) type Fixed3 = [i64; 3];

/// Fractional bits of a length.
pub(crate) const LENGTH_BITS: u32 = 8;
/// One engine unit.
pub(crate) const ONE: i64 = 1 << LENGTH_BITS;
/// Fractional bits of a unit vector or share.
pub(crate) const UNIT_BITS: u32 = 30;
/// Length of a unit vector, the whole tick, a share of everything.
pub(crate) const UNIT: i64 = 1 << UNIT_BITS;

#[inline]
pub(crate) fn from_units(v: [i32; 3]) -> Fixed3 {
    v.map(|c| i64::from(c) << LENGTH_BITS)
}

/// `v / 2^bits`, to the nearest whole number, halves away from zero.
#[inline]
pub(crate) const fn round_shift(v: i64, bits: u32) -> i64 {
    (v + (1 << (bits - 1)) + (v >> 63)) >> bits
}

/// [`round_shift`] of a wide product.
#[inline]
pub(crate) const fn round_shift_wide(v: i128, bits: u32) -> i64 {
    ((v + (1 << (bits - 1)) + (v >> 127)) >> bits) as i64
}

/// Nearest whole unit, halves away from zero.
#[inline]
pub(crate) fn round_to_units(v: i64) -> i64 {
    round_shift(v, LENGTH_BITS)
}

#[inline]
pub(crate) fn add(a: Fixed3, b: Fixed3) -> Fixed3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub(crate) fn sub(a: Fixed3, b: Fixed3) -> Fixed3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Offset `a - b` of two positions.
#[inline]
pub(crate) fn offset(a: [i32; 3], b: [i32; 3]) -> Fixed3 {
    [0, 1, 2].map(|k| (i64::from(a[k]) - i64::from(b[k])) << LENGTH_BITS)
}

/// The farthest a push may move a body in one tick, 10 m on each axis: 32
/// times what the greatest speed covers. A body squeezed between two that
/// nearly face each other could be sent any distance, whose square would not
/// fit.
pub(crate) const FARTHEST_PUSH: i64 = ONE << 20;

#[inline]
pub(crate) fn within_push(v: Fixed3) -> Fixed3 {
    v.map(|c| c.clamp(-FARTHEST_PUSH, FARTHEST_PUSH))
}

/// Exact dot product; of two lengths it is in 1/65,536 square units.
#[inline]
pub(crate) fn dot(a: Fixed3, b: Fixed3) -> i64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `v * share`, `share` in [`UNIT`]ths.
#[inline]
pub(crate) fn part(v: i64, share: i64) -> i64 {
    round_shift(v * share, UNIT_BITS)
}

/// `v * share` per axis: also a unit vector `v` times a length.
#[inline]
pub(crate) fn scale(v: Fixed3, share: i64) -> Fixed3 {
    v.map(|c| part(c, share))
}

/// The unit vector `n` times `share` of the length `far`, rounded once.
#[inline]
pub(crate) fn along_by(n: Fixed3, far: i64, share: i64) -> Fixed3 {
    let far = i128::from(far * share);
    n.map(|c| round_shift_wide(far * i128::from(c), 2 * UNIT_BITS))
}

/// `num / den` to the nearest whole number, halves away from zero; `den` must
/// be positive.
#[inline]
pub(crate) fn round_div(num: i64, den: i64) -> i64 {
    (num + num.signum() * (den / 2)) / den
}

/// Length of `v` along the unit vector `n`.
#[inline]
pub(crate) fn along(v: Fixed3, n: Fixed3) -> i64 {
    round_shift(dot(v, n), UNIT_BITS)
}

/// Length of `v`, rounded down.
#[inline]
pub(crate) fn length(v: Fixed3) -> i64 {
    sqrt(dot(v, v) as u64) as i64
}

/// Unit vector along `v`; `None` for a zero vector.
#[inline]
pub(crate) fn unit(v: Fixed3) -> Option<Fixed3> {
    let len_sq = dot(v, v) as u64;
    (len_sq > 0).then(|| unit_from(v, inverse_sqrt(len_sq)))
}

/// [`length`] and [`unit`] of a vector that is not zero, from one root.
#[inline]
pub(crate) fn length_and_unit(v: Fixed3) -> Option<(i64, Fixed3)> {
    let len_sq = dot(v, v) as u64;
    (len_sq > 0).then(|| {
        let inverse = inverse_sqrt(len_sq);
        (sqrt_from(len_sq, inverse) as i64, unit_from(v, inverse))
    })
}

#[inline]
fn unit_from(v: Fixed3, (inverse, half_shift): (u64, u32)) -> Fixed3 {
    // inverse / 2^31 / 2^(32 - half_shift) is 1 / |v|.
    let bits = 31 + 32 - half_shift - UNIT_BITS;
    v.map(|c| round_shift(c * inverse as i64, bits))
}

/// `num / den` in [`UNIT`]ths, rounded down, kept in `0..=UNIT`. `den` must
/// be positive. Off by at most a [`UNIT`]th or two for huge terms.
#[inline]
pub(crate) fn ratio(num: i64, den: i64) -> i64 {
    debug_assert!(den > 0);
    if num <= 0 {
        return 0;
    }
    if num >= den {
        return UNIT;
    }
    let shift = 33u32.saturating_sub(den.leading_zeros());
    (((num >> shift) << UNIT_BITS) / (den >> shift)).min(UNIT)
}

/// [`ratio`] of wide products.
#[inline]
pub(crate) fn ratio_wide(num: i128, den: i128) -> i64 {
    debug_assert!(den > 0);
    if num <= 0 {
        return 0;
    }
    if num >= den {
        return UNIT;
    }
    let shift = 65u32.saturating_sub(den.leading_zeros());
    ratio((num >> shift) as i64, (den >> shift) as i64)
}

/// `1 / sqrt(x)` as `(y, h)`: `1 / sqrt(x * 2^(2h) / 2^64) = y / 2^31`, `x > 0`,
/// good to about 2^-29 of its value.
#[inline]
fn inverse_sqrt(x: u64) -> (u64, u32) {
    let half_shift = x.leading_zeros() / 2;
    let top = (x << (2 * half_shift)) >> 32; // a 2^32nd, from 1/4 to 1
    // Two Newton steps y (3 - x y^2) / 2 from a table good to 9 bits.
    let y = u64::from(SEEDS[(top >> 23) as usize - 128]); // a 2^15th, up to 2
    let error = (top * (y * y)) >> 32;
    let y = (y * ((3 << 30) - error)) >> 16; // a 2^30th
    let error = (((y * y) >> 29) * top) >> 32;
    ((y * ((3 << 31) - error)) >> 31, half_shift)
}

/// `1 / sqrt(m)` in 2^15ths at the middle of 384 equal steps of `m` from 1/4 to 1.
const SEEDS: [u16; 384] = {
    let mut seeds = [0; 384];
    let mut k = 0;
    while k < 384 {
        // m = (2k + 257) / 1024, and the seed is sqrt(2^30 / m).
        seeds[k] = ((1u64 << 40) / (2 * k as u64 + 257)).isqrt() as u16;
        k += 1;
    }
    seeds
};

/// Square root, rounded down.
#[inline]
pub(crate) fn sqrt(x: u64) -> u64 {
    if x == 0 {
        return 0;
    }
    sqrt_from(x, inverse_sqrt(x))
}

/// [`sqrt`] of `x > 0` from its [`inverse_sqrt`].
#[inline]
fn sqrt_from(x: u64, (inverse, half_shift): (u64, u32)) -> u64 {
    let top = (x << (2 * half_shift)) >> 32;
    let mut root = ((top * inverse) >> 31) >> half_shift;
    // The estimate is off by a few in the last place of 32 bits.
    let error = x.wrapping_sub(root.wrapping_mul(root)) as i64;
    root = (root as i64 + (((error >> 2) * (inverse >> 16) as i64) >> 13 >> (32 - half_shift) >> 1)) as u64;
    while root.checked_mul(root).is_none_or(|sq| sq > x) {
        root -= 1;
    }
    while (root + 1).checked_mul(root + 1).is_some_and(|sq| sq <= x) {
        root += 1;
    }
    root
}

/// Square root of a wide number, rounded down to 31 significant bits.
#[inline]
pub(crate) fn sqrt_wide(x: i128) -> i64 {
    debug_assert!(x >= 0);
    let half_shift = 65u32.saturating_sub(x.leading_zeros()).div_ceil(2);
    (sqrt((x >> (2 * half_shift)) as u64) << half_shift) as i64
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
    let left = total - (units << LENGTH_BITS);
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

    /// Numbers of every size, from a fixed sequence.
    fn numbers(count: usize) -> impl Iterator<Item = u64> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        (0..count).map(move |k| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state >> (k % 64)
        })
    }

    #[test]
    fn roots_are_exact() {
        let edges = (0..64).flat_map(|b| [1u64 << b, (1 << b) - 1, (1 << b) + 1]);
        let squares = (1..=32).map(|b| ((1u64 << b) - 1).pow(2)).flat_map(|s| [s, s - 1, s + 1]);
        for x in edges.chain(squares).chain([u64::MAX]).chain(numbers(200_000)) {
            assert_eq!(sqrt(x), x.isqrt(), "{x}");
        }
    }

    #[test]
    fn wide_roots_and_ratios_keep_thirty_bits() {
        let numbers: Vec<u64> = numbers(60_000).collect();
        for pair in numbers.chunks_exact(2) {
            let (a, b) = (i128::from(pair[0] >> 2), i128::from(pair[1] >> 2) + 1);
            let root = i128::from(sqrt_wide(a * b));
            let error = a * b - root * root;
            assert!(error >= 0 && error <= (a * b >> 28) + 2 * root + 1, "{a} {b} {root}");
            let exact = if a >= b { UNIT } else { ((a << UNIT_BITS) / b) as i64 };
            assert!((ratio(a as i64, b as i64) - exact).abs() <= 3, "{a} / {b}");
            assert!((ratio_wide(a * b, b * b) - exact).abs() <= 3, "{a} / {b}");
        }
    }

    #[test]
    fn unit_vectors_have_length_one_at_every_size() {
        let numbers: Vec<u64> = numbers(90_000).collect();
        for c in numbers.chunks_exact(3) {
            let shift = 34 + (c[0] % 30) as u32;
            let v = [0, 1, 2].map(|a| (c[a].wrapping_mul(0x9E37_79B9_7F4A_7C15) as i64) >> shift);
            let Some(n) = unit(v) else { continue };
            assert!((sqrt(dot(n, n) as u64) as i64 - UNIT).abs() <= 3, "{v:?} {n:?}");
            assert_eq!(unit(v.map(|c| -c)), Some(n.map(|c| -c)));
            // It points along v: nothing is left across it but rounding.
            let left = sub(v, scale(n, length(v)));
            assert!(left.iter().all(|c| c.abs() <= 3), "{v:?} {left:?}");
        }
        assert_eq!(unit([0; 3]), None);
        assert_eq!(unit([0, -1, 0]), Some([0, -UNIT, 0]));
    }

    #[test]
    fn rounding_is_the_same_from_both_sides() {
        for (v, rounded) in [(127, 0), (128, 1), (129, 1), (383, 1), (384, 2)] {
            assert_eq!((round_to_units(v), round_to_units(-v)), (rounded, -rounded));
            let wide = i128::from(v) << 60;
            assert_eq!((round_shift_wide(wide, 68), round_shift_wide(-wide, 68)), (rounded, -rounded));
        }
    }

    /// The largest offset the module promises to take.
    #[test]
    fn nothing_overflows_at_the_edge_of_the_range() {
        let far = [(1 << 30) - 1; 3];
        let near = far.map(|c: i64| -c);
        assert_eq!(dot(far, near), -3 * far[0] * far[0]);
        let n = unit(far).unwrap();
        assert!((along(far, n) - length(far)).abs() <= 3);
        assert!((along(near, n) + length(far)).abs() <= 3);
        assert_eq!(scale(far, UNIT), far);
    }
}
