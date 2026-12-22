//! A share of something, such as a damping or friction factor.

use crate::fixed::UNIT;

/// A number from 0 to 1, held as a whole number of 2^30ths. Written as a
/// decimal where a game or test sets it, and converted there, once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fraction(i32);

impl Fraction {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(UNIT as i32);

    /// The nearest 2^30th to `value`.
    ///
    /// # Panics
    /// If `value` is not from 0 to 1.
    pub fn new(value: f64) -> Self {
        assert!((0.0..=1.0).contains(&value), "{value} is not from 0 to 1");
        Self((value * UNIT as f64).round() as i32)
    }

    /// In 2^30ths.
    pub(crate) fn share(self) -> i64 {
        i64::from(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_round_to_the_nearest_step() {
        assert_eq!((Fraction::new(0.0), Fraction::new(1.0)), (Fraction::NONE, Fraction::ALL));
        assert_eq!(Fraction::new(0.97).share(), 1_041_529_569);
    }

    #[test]
    #[should_panic(expected = "not from 0 to 1")]
    fn a_share_above_one_is_refused() {
        Fraction::new(1.5);
    }
}
