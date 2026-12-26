//! How far a system looks, as a type with a name.

use super::{Distance, WorldLimits};

/// One reason to look around, such as hearing, and how far that goes at
/// most. Define it with [`define_range!`](crate::define_range).
pub trait LookRange: 'static {
    /// In engine units, at most `LOOK` of the world.
    const LIMIT: i32;
    type World: WorldLimits;

    /// As far as this range goes.
    const FULL: Distance<Self> = Distance::up_to(Self::LIMIT);
}

/// Define a range: a kind of looking and how far it goes at most.
///
/// Queries take a distance of a range, not a plain number. So none looks
/// farther than the servers of the game have copies for.
///
/// ```
/// use latch_core::{define_range, distance};
///
/// define_range!(Hearing, 20 METERS);
///
/// let far = Hearing::full();              // 20 m
/// let close = distance!(Hearing, 1.5 METERS);
/// let drawn = Hearing::up_to(3_000_000);  // from game data: 30 m become 20 m
/// assert_eq!((far.units(), close.units(), drawn.units()), (2_000_000, 150_000, 2_000_000));
/// ```
///
/// A range belongs to a world: [`StandardLimits`](crate::ecs::query::StandardLimits)
/// (60 m), or one named after `in`. One that goes farther does not compile:
///
/// ```compile_fail
/// latch_core::define_range!(Rifle, 61 METERS);
/// ```
/// ```
/// latch_core::define_world_limits!(Hills { look: 300 METERS, widest_body: 10 METERS });
/// latch_core::define_range!(Rifle, 300 METERS in Hills);
/// ```
/// ```compile_fail
/// latch_core::define_world_limits!(Hills { look: 300 METERS, widest_body: 10 METERS });
/// latch_core::define_range!(Rifle, 301 METERS in Hills);
/// ```
#[macro_export]
macro_rules! define_range {
    ($(#[$meta:meta])* $vis:vis $name:ident, $limit:literal METERS) => {
        $crate::define_range!(
            $(#[$meta])* $vis $name, $limit METERS in $crate::ecs::query::StandardLimits
        );
    };
    ($(#[$meta:meta])* $vis:vis $name:ident, $limit:literal METERS in $world:ty) => {
        $(#[$meta])*
        $vis struct $name;

        impl $crate::ecs::query::LookRange for $name {
            const LIMIT: i32 = $crate::units::fixed_meters($limit as f64);
            type World = $world;
        }

        #[allow(dead_code)]
        impl $name {
            /// As far as this range goes.
            $vis const fn full() -> $crate::ecs::query::Distance<Self> {
                <Self as $crate::ecs::query::LookRange>::FULL
            }

            /// A distance from game data, in engine units. One beyond this
            /// range is shortened to it.
            $vis const fn up_to(units: i32) -> $crate::ecs::query::Distance<Self> {
                $crate::ecs::query::Distance::up_to(units)
            }
        }

        const _: () = assert!(
            <$name as $crate::ecs::query::LookRange>::LIMIT
                <= <$world as $crate::ecs::query::WorldLimits>::LOOK,
            concat!(
                "range `", stringify!($name), "` (", stringify!($limit), " m) is longer than the systems of \
                 its world look (60 m, unless it names limits: see define_world_limits!)"
            )
        );
    };
}
