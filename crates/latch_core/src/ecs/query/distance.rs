use super::LookRange;
use std::fmt;
use std::marker::PhantomData;

/// How far a query looks: never beyond the [`LookRange`] `R`.
///
/// Get one from the range: `Hearing::full()`, `Hearing::up_to(units)` for
/// game data, or [`distance!`](crate::distance) for a fixed one.
pub struct Distance<R: ?Sized> {
    units: i32,
    range: PhantomData<fn() -> R>,
}

impl<R: LookRange + ?Sized> Distance<R> {
    /// `units` engine units, or the whole range if that is less. Nothing is
    /// within a distance below 0.
    #[inline]
    pub const fn up_to(units: i32) -> Self {
        Self {
            units: if units < R::LIMIT { units } else { R::LIMIT },
            range: PhantomData,
        }
    }

    /// For [`distance!`](crate::distance), when the game is compiled.
    #[doc(hidden)]
    pub const fn fixed(units: i32) -> Self {
        assert!(
            units <= R::LIMIT,
            "this distance goes beyond its range: shorten it or widen the range"
        );
        Self::up_to(units)
    }

    /// In engine units.
    #[inline]
    pub const fn units(self) -> i32 {
        self.units
    }
}

impl<R: ?Sized> Clone for Distance<R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<R: ?Sized> Copy for Distance<R> {}

impl<R: ?Sized> fmt::Debug for Distance<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Distance({})", self.units)
    }
}

/// A fixed distance of a range. One beyond the range does not compile.
///
/// ```
/// latch_core::define_range!(Hearing, 20 METERS);
/// assert_eq!(latch_core::distance!(Hearing, 20 METERS).units(), 2_000_000);
/// ```
/// ```compile_fail
/// latch_core::define_range!(Hearing, 20 METERS);
/// latch_core::distance!(Hearing, 20.5 METERS);
/// ```
#[macro_export]
macro_rules! distance {
    ($range:ty, $meters:literal METERS) => {{
        const DISTANCE: $crate::ecs::query::Distance<$range> =
            $crate::ecs::query::Distance::fixed($crate::units::fixed_meters($meters as f64));
        DISTANCE
    }};
}
