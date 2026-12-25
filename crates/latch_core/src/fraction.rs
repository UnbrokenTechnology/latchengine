//! A share of something, such as a damping or friction factor.

/// 2^30: a fraction this large is 1.
const UNIT: i32 = 1 << 30;

/// A number from 0 to 1, held as a whole number of 2^30ths. Written as a
/// decimal where a game or test sets it, and converted there, once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fraction(i32);

impl Fraction {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(UNIT);

    /// The nearest 2^30th to `value`.
    ///
    /// # Panics
    /// If `value` is not from 0 to 1.
    pub fn new(value: f64) -> Self {
        assert!((0.0..=1.0).contains(&value), "{value} is not from 0 to 1");
        Self((value * f64::from(UNIT)).round() as i32)
    }

    /// For use inside a resolver. Exact division by a power of two.
    pub(crate) fn to_f32(self) -> f32 {
        self.0 as f32 / UNIT as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_round_to_the_nearest_step() {
        assert_eq!(
            (Fraction::new(0.0), Fraction::new(1.0)),
            (Fraction::NONE, Fraction::ALL)
        );
        assert_eq!(Fraction::new(0.97).0, 1_041_529_569);
    }

    #[test]
    fn a_resolver_gets_the_fraction_as_a_float() {
        for percent in 0..=100u8 {
            let value = f64::from(percent) / 100.0;
            let off = f64::from(Fraction::new(value).to_f32()) - value;
            assert!(off.abs() <= 0.5f64.powi(25), "{value}: off by {off}");
        }
        // The usual settings give the very float a literal would.
        for (value, literal) in [(0.2, 0.2f32), (0.9, 0.9), (0.99, 0.99)] {
            assert_eq!(Fraction::new(value).to_f32(), literal);
        }
    }

    #[test]
    #[should_panic(expected = "not from 0 to 1")]
    fn a_share_above_one_is_refused() {
        Fraction::new(1.5);
    }
}
