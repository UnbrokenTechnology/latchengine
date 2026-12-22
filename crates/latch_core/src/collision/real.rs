//! The float type of the float-inside kernel (`float_kernel.rs`): `f32` or
//! `f64`, and the only operations that kernel may use on it.
//!
//! IEEE 754 fixes the result bits of `+ - * /`, `sqrt`, comparisons and
//! conversions to and from integers, in round-to-nearest-even, on every CPU
//! that follows it without extended precision (x86-64 with SSE2, arm64).
//! Nothing else is used: no `mul_add`, no `min`/`max`/`signum`/`round` of the
//! standard library (their answer for `-0.0` or their code may differ by
//! platform), nothing from the platform's maths library.

use std::ops::{Add, Div, Mul, Neg, Sub};

/// EXPERIMENT (float inside the solver).
pub(crate) trait Real:
    Copy + PartialOrd + PartialEq + Default + Send + Sync + 'static + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self> + Neg<Output = Self>
{
    const ZERO: Self;
    const ONE: Self;
    const HALF: Self;
    /// Nearest value to a whole number (exact below 2^24 for `f32`, 2^53 for `f64`).
    fn from_i64(v: i64) -> Self;
    /// Exact for every `i32` in `f64`; nearest (ties to even) in `f32`.
    fn from_i32(v: i32) -> Self;
    /// Towards zero. The caller keeps the value in range.
    fn truncated(self) -> i64;
    /// Correctly rounded square root (one CPU instruction). The caller keeps
    /// the value at or above zero.
    fn root(self) -> Self;
    /// Finite and not subnormal (zero counts).
    fn is_plain(self) -> bool;
}

macro_rules! real {
    ($t:ty) => {
        impl Real for $t {
            const ZERO: Self = 0.0;
            const ONE: Self = 1.0;
            const HALF: Self = 0.5;
            #[inline(always)]
            fn from_i64(v: i64) -> Self {
                v as $t
            }
            #[inline(always)]
            fn from_i32(v: i32) -> Self {
                v as $t
            }
            #[inline(always)]
            fn truncated(self) -> i64 {
                self as i64
            }
            #[inline(always)]
            fn root(self) -> Self {
                self.sqrt()
            }
            #[inline(always)]
            fn is_plain(self) -> bool {
                self == 0.0 || self.is_normal()
            }
        }
    };
}
real!(f32);
real!(f64);

pub(crate) type Real3<R> = [R; 3];

#[inline(always)]
pub(crate) fn add<R: Real>(a: Real3<R>, b: Real3<R>) -> Real3<R> {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline(always)]
pub(crate) fn sub<R: Real>(a: Real3<R>, b: Real3<R>) -> Real3<R> {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline(always)]
pub(crate) fn scale<R: Real>(v: Real3<R>, k: R) -> Real3<R> {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// Summed left to right: `(x + y) + z`, always.
#[inline(always)]
pub(crate) fn dot<R: Real>(a: Real3<R>, b: Real3<R>) -> R {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `num / den` kept in `0..=1`; `den` must be above zero.
#[inline(always)]
pub(crate) fn ratio<R: Real>(num: R, den: R) -> R {
    if num <= R::ZERO {
        R::ZERO
    } else if num >= den {
        R::ONE
    } else {
        num / den
    }
}

/// The one rule that turns a float back into a whole number: the nearest,
/// halves away from zero (as `fixed::round_shift` does). `v - trunc(v)` is
/// exact, so no rounding happens before the decision.
#[inline(always)]
pub(crate) fn nearest<R: Real>(v: R) -> i64 {
    let whole = v.truncated();
    let rest = v - R::from_i64(whole);
    if rest >= R::HALF {
        whole + 1
    } else if rest <= -R::HALF {
        whole - 1
    } else {
        whole
    }
}

/// Does this thread compute floats the way the kernel needs: round to
/// nearest even, subnormals kept (no flush-to-zero, no denormals-are-zero)?
/// A host that changed the CPU's float mode fails here.
pub(crate) fn float_mode_is_standard() -> bool {
    use std::hint::black_box;
    let tiny = black_box(f32::MIN_POSITIVE);
    let keeps_subnormals = tiny / black_box(2.0f32) > 0.0 && black_box(tiny / 2.0) + black_box(tiny / 2.0) == tiny;
    let one = black_box(1.0f64);
    let ulp = black_box(f64::EPSILON);
    // Ties to even: 1 + ulp/2 is 1, 1 + 3 ulp/2 is 1 + 2 ulp; the same below zero.
    let nearest_even = one + ulp / 2.0 == one && one + 1.5 * ulp == one + 2.0 * ulp && -one - ulp / 2.0 == -one;
    keeps_subnormals && nearest_even
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rounds_halves_away_from_zero_like_the_fixed_point_rule() {
        for (v, n) in [(0.0, 0), (0.49, 0), (0.5, 1), (1.5, 2), (2.5, 3), (-0.5, -1), (-0.49, 0), (-2.5, -3), (1e9, 1_000_000_000)] {
            assert_eq!(nearest::<f64>(v), n, "{v}");
            assert_eq!(nearest::<f32>(v as f32), n, "{v}");
            assert_eq!(nearest::<f64>(-v), -n, "{v}");
        }
    }

    #[test]
    fn the_float_mode_of_a_test_thread_is_standard() {
        assert!(float_mode_is_standard());
    }
}
