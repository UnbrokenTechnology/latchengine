//! Maths that gives the same bits on every CPU and operating system.
//!
//! A step uses whole numbers only. Metres and degrees are converted when
//! something is created, with what IEEE 754 defines exactly: `+ - * /`,
//! `sqrt`, rounding, comparing and converting. `sin`, `exp`, `powi` and the
//! like come from the platform's library and differ in the last bit between
//! systems (`tests/same_bits_guard.rs` refuses them; the recordings in
//! `latch_net/tests/golden` are the proof).

pub use glam::*;

use crate::scheduler::mix;

/// Pseudo-random numbers (SplitMix64) in whole numbers only.
///
/// In a system, take one per entity and tick from
/// [`TickInfo::rng`](crate::scheduler::TickInfo::rng) and drop it with the
/// tick. One kept across ticks, or shared by entities, would depend on what
/// ran before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        let out = mix(self.state);
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        out
    }

    /// Evenly in `0..bound`; 0 if `bound` is 0.
    pub fn below(&mut self, bound: u32) -> u32 {
        // The high half of a 96-bit product: off by less than one in 2^32.
        ((u128::from(self.next_u64()) * u128::from(bound)) >> 64) as u32
    }

    /// Evenly in `low..=high`. Panics if `low > high`.
    pub fn between(&mut self, low: i32, high: i32) -> i32 {
        assert!(low <= high, "{low} > {high}");
        let count = (i64::from(high) - i64::from(low) + 1) as u128;
        let up = ((u128::from(self.next_u64()) * count) >> 64) as i64;
        (i64::from(low) + up) as i32
    }
}

/// Sine and cosine of an angle in degrees, to about 1e-15. Multiples of 90
/// degrees are exact. `f64::sin_cos` differs between platforms; this does not.
pub fn sin_cos_degrees(degrees: f64) -> (f64, f64) {
    // `%` is exact, and so is the subtraction: at most 45 degrees are left.
    let turn = degrees % 360.;
    let quarters = (turn / 90.).round();
    let x = (turn - quarters * 90.) * (std::f64::consts::PI / 180.);
    let square = x * x;
    // Taylor series from the smallest term up: 1 - x²/a·(1 - x²/b·(...)).
    let series = |divisors: [f64; 8]| {
        let terms = divisors.iter().rev();
        terms.fold(1., |sum, divisor| 1. - square / divisor * sum)
    };
    let sin = x * series([6., 20., 42., 72., 110., 156., 210., 272.]);
    let cos = series([2., 12., 30., 56., 90., 132., 182., 240.]);
    match (quarters as i32).rem_euclid(4) {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_and_cosine_are_close_and_the_same_everywhere() {
        let mut bits = 0u64;
        for n in -40_000..=40_000 {
            let degrees = f64::from(n) / 50.;
            let (sin, cos) = sin_cos_degrees(degrees);
            let expected = degrees.to_radians().sin_cos();
            assert!((sin - expected.0).abs() < 5e-15, "sin {degrees}");
            assert!((cos - expected.1).abs() < 5e-15, "cos {degrees}");
            bits = mix(bits ^ sin.to_bits());
            bits = mix(bits ^ cos.to_bits());
        }
        assert_eq!(bits, 0x2310_53D8_4123_9E29, "{bits:#018x}");
        for (degrees, expected) in [(0., (0., 1.)), (90., (1., 0.)), (-180., (0., -1.))] {
            assert_eq!(sin_cos_degrees(degrees), expected);
        }
    }

    #[test]
    fn random_numbers_are_the_recorded_ones_and_spread_evenly() {
        // The first outputs of SplitMix64 from seed 0, as published.
        let mut rng = Rng::new(0);
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        let mut counts = [0; 7];
        for _ in 0..70_000 {
            counts[rng.below(7) as usize] += 1;
            assert!((-3..=3).contains(&rng.between(-3, 3)));
        }
        assert!(counts.iter().all(|c| (9_500..10_500).contains(c)));
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.between(i32::MAX, i32::MAX), i32::MAX);
        rng.between(i32::MIN, i32::MAX);
    }
}
