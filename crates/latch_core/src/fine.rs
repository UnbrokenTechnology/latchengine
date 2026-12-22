//! Finer numbers for systems of equations and for the level.
//!
//! - A length is 1/2^24 of an engine unit in an `i64` ([`Fine3`]). A mass a
//!   million times another needs steps a million times smaller than the 1/256
//!   unit of the contact passes ([`crate::fixed`]): the heavy one moves by
//!   that little, and its share of a push must still be right. The level needs
//!   them because errors on a long slope must stay below a step of the result.
//!   The whole world (2^32 units across) takes 56 of the 63 bits.
//! - An axis of a level box, and a moment of a sweep, is a [`AXIS`]th
//!   (1/2^60): a box can be kilometres long, and its far corner must not move
//!   when its axes are rounded.
//!
//! Products are `i128`. What leaves for the contact passes is rounded once to
//! `Fixed3`, what leaves the level once to whole units.

use crate::fixed::{round_shift, round_shift_wide, sqrt_wide, unit, Fixed3, LENGTH_BITS, UNIT, UNIT_BITS};

pub(crate) type Fine3 = [i64; 3];

pub(crate) const FINE_BITS: u32 = 24;
/// One engine unit.
pub(crate) const FINE: i64 = 1 << FINE_BITS;

/// Fractional bits of an axis or a moment.
pub(crate) const AXIS_BITS: u32 = 60;
/// Length of an axis, the whole sweep.
pub(crate) const AXIS: i64 = 1 << AXIS_BITS;

#[inline]
pub(crate) fn fine(v: Fixed3) -> Fine3 {
    v.map(|c| c << (FINE_BITS - LENGTH_BITS))
}

#[inline]
pub(crate) fn to_fixed(v: Fine3) -> Fixed3 {
    v.map(|c| round_shift(c, FINE_BITS - LENGTH_BITS))
}

#[inline]
pub(crate) fn wide_dot(a: [i64; 3], b: [i64; 3]) -> i128 {
    let by = |k: usize| i128::from(a[k]) * i128::from(b[k]);
    by(0) + by(1) + by(2)
}

/// Length of `v` along the unit vector `n`.
#[inline]
pub(crate) fn along(n: Fixed3, v: Fine3) -> i64 {
    round_shift_wide(wide_dot(n, v), UNIT_BITS)
}

/// Length of `v`, good to its last place or two.
#[inline]
pub(crate) fn length(v: [i64; 3]) -> i64 {
    root(wide_dot(v, v))
}

/// Square root, good to its last place or two.
pub(crate) fn root(sq: i128) -> i64 {
    if sq <= 0 {
        return 0;
    }
    let near = i128::from(sqrt_wide(sq)).max(1);
    (near + (sq - near * near) / (2 * near)) as i64
}

/// `v * share`, `share` in [`AXIS`]ths: also a part of an axis.
#[inline]
pub(crate) fn share_of(v: i64, share: i64) -> i64 {
    round_shift_wide(i128::from(v) * i128::from(share), AXIS_BITS)
}

/// The axis `n` times the length `far`; also a path at the moment `far`.
#[inline]
pub(crate) fn along_axis(n: [i64; 3], far: i64) -> Fine3 {
    n.map(|c| share_of(c, far))
}

/// Length of `v` along the axis `n`, or the cosine between two axes.
#[inline]
pub(crate) fn on_axis(v: [i64; 3], n: [i64; 3]) -> i64 {
    round_shift_wide(wide_dot(v, n), AXIS_BITS)
}

/// The axis along `v`; `None` if nothing is left of it.
#[inline]
pub(crate) fn axis(v: [i64; 3]) -> Option<[i64; 3]> {
    let long = i128::from(length(v));
    (long > 0).then(|| v.map(|c| ((i128::from(c) << AXIS_BITS) / long) as i64))
}

/// Unit vector along `v`. Two joined centres in one point have no
/// direction: any will do.
pub(crate) fn direction(v: Fine3) -> Fixed3 {
    // Scaled so that the largest coordinate has 30 bits.
    let bits = 64 - (v[0].unsigned_abs() | v[1].unsigned_abs() | v[2].unsigned_abs()).leading_zeros();
    let scaled = if bits > 30 { v.map(|c| round_shift(c, bits - 30)) } else { v.map(|c| c << (30 - bits)) };
    unit(scaled).unwrap_or([0, UNIT, 0])
}

/// `num * 2^bits / den`; `den` must be positive. Where the product would not
/// fit, low bits of `den` make room.
#[inline]
pub(crate) fn quotient(num: i128, den: i128, bits: u32) -> i128 {
    let room = (num.unsigned_abs().leading_zeros() - 1).min(bits);
    (num << room) / (den >> (bits - room)).max(1)
}

/// `a * b / 2^bits`, rounded down. Where the product would not fit, the
/// bigger term's low bits make room; what is still too big stops at the end
/// of the range.
#[inline]
pub(crate) fn product(a: i128, b: i128, bits: u32) -> i128 {
    let used = |v: i128| 128 - v.unsigned_abs().leading_zeros();
    let (big, small) = if used(a) >= used(b) { (a, b) } else { (b, a) };
    let drop = (used(big) + used(small)).saturating_sub(126).min(bits);
    (big >> drop).saturating_mul(small) >> (bits - drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_links_keep_their_last_places() {
        for (v, long) in [([3, 4, 0], 5), ([3, 0, -4], 5), ([2, 3, 6], 7)] {
            for size in [1, FINE, 1_000 * FINE + 1, 400_000_000 * FINE] {
                let v = v.map(|c: i64| c * size);
                assert!((length(v) - long * size).abs() <= 1, "{v:?}");
                let n = direction(v);
                for k in 0..3 {
                    let exact = i128::from(v[k]) * i128::from(UNIT) / i128::from(long * size);
                    assert!((i128::from(n[k]) - exact).abs() <= 3, "{v:?} {n:?}");
                }
            }
        }
        assert_eq!((length([0; 3]), direction([0; 3])), (0, [0, UNIT, 0]));
    }

    #[test]
    fn products_make_room() {
        assert_eq!((product(-6, 7, 1), product(1 << 80, 1 << 40, 20)), (-21, 1 << 100));
        let huge = product((1 << 90) + 1, -3 << 50, 40);
        assert!((huge + (3 << 100)).abs() <= 1 << 60, "{huge}");
        assert_eq!(product(1 << 120, 1 << 120, 40), i128::MAX);
    }

    #[test]
    fn quotients_make_room() {
        assert_eq!(quotient(-3 << 20, 2, 10), -3 << 29);
        let huge = quotient(1 << 100, 3 << 60, 40);
        let exact = (1i128 << 80) / 3;
        assert!((huge - exact).abs() < exact >> 40);
    }
}
