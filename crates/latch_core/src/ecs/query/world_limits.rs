//! How far the systems of a game look at most, and how wide its bodies are.

use super::Extent;
use crate::collision::SphereBody;
use crate::ecs::{Component, ComponentId};
use crate::scheduler::value_of;
use crate::Body;

/// What a game says once about its world. Define it with
/// [`define_world_limits!`](crate::define_world_limits) and give it to
/// [`Schedule::with_limits`](crate::scheduler::Schedule::with_limits). A
/// game that says nothing has [`StandardLimits`].
///
/// A server has copies of other servers' entities up to a distance from its
/// border. These limits say which distance is enough, so that no query
/// misses an entity because it belongs to another server.
pub trait WorldLimits: 'static {
    /// The longest [`LookRange`](super::LookRange), in engine units.
    const LOOK: i32;
    /// Width of the widest [`Body`] or [`SphereBody`], in engine units. Its
    /// height does not matter, and level boxes do not count.
    const WIDEST_BODY: i32;
    /// How far across a border a server needs copies, in engine units: a
    /// body is copied by its center, so half of the widest one is added.
    const MARGIN: u32 = Limits::of::<Self>().margin();
}

/// The limits of a game that states none: it looks at most 60 m far, and
/// its bodies are at most 10 m wide.
pub struct StandardLimits;

impl WorldLimits for StandardLimits {
    const LOOK: i32 = 60 * crate::units::UNITS_PER_METER;
    const WIDEST_BODY: i32 = 10 * crate::units::UNITS_PER_METER;
}

/// Define the limits of a game's world. State them once, as small as the
/// game allows: with several servers, more distance means more copies.
///
/// ```
/// latch_core::define_world_limits!(pub Orchard { look: 80 METERS, widest_body: 2.5 METERS });
/// latch_core::define_range!(pub Sight, 75 METERS in Orchard);
/// ```
#[macro_export]
macro_rules! define_world_limits {
    ($(#[$meta:meta])* $vis:vis $name:ident {
        look: $look:literal METERS, widest_body: $widest:literal METERS $(,)?
    }) => {
        $(#[$meta])*
        $vis struct $name;

        impl $crate::ecs::query::WorldLimits for $name {
            const LOOK: i32 = $crate::units::fixed_meters($look as f64);
            const WIDEST_BODY: i32 = $crate::units::fixed_meters($widest as f64);
        }
    };
}

/// [`WorldLimits`] as values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub look: i32,
    pub widest_body: i32,
}

impl Limits {
    pub const fn of<L: WorldLimits + ?Sized>() -> Self {
        Self {
            look: L::LOOK,
            widest_body: L::WIDEST_BODY,
        }
    }

    /// As [`WorldLimits::MARGIN`].
    pub const fn margin(self) -> u32 {
        let margin = self.look as u32 + (self.widest_body as u32).div_ceil(2);
        // The most a border margin can be.
        if margin > i32::MAX as u32 {
            i32::MAX as u32
        } else {
            margin
        }
    }

    /// The width of a new entity's body, if it is too wide. `parts` are its
    /// components.
    pub(crate) fn too_wide<'a>(
        self,
        parts: impl Iterator<Item = (ComponentId, &'a [u8])>,
    ) -> Option<i64> {
        let mut widest = 0;
        for (component, bytes) in parts {
            if component == Body::id() {
                widest = widest.max(width::<Body>(bytes));
            } else if component == SphereBody::id() {
                widest = widest.max(value_of::<SphereBody>(bytes).map_or(0, |b| b.diameter.into()));
            }
        }
        (widest > i64::from(self.widest_body)).then_some(widest)
    }

    /// In a debug build, panic if a query may look farther than the game
    /// said: with several servers its answer could miss an entity.
    #[inline]
    pub(super) fn check_look(limits: Option<Self>, range: i32) {
        debug_assert!(
            limits.is_none_or(|limits| range <= limits.look),
            "a query has a range of {}, but the systems of this game look at most {} far. State \
             the limits of its world with Schedule::with_limits (docs/border-exchange.md)",
            in_meters(range.into()),
            in_meters(limits.map_or(0, |l| l.look.into())),
        );
    }

    /// In a debug build, panic if a body has grown too wide.
    pub(super) fn check_widest(limits: Option<Self>, radius: i32) {
        let width = 2 * i64::from(radius);
        debug_assert!(
            limits.is_none_or(|limits| width <= i64::from(limits.widest_body)),
            "a body is {} wide, but the widest of this game is {}. State the limits of its world \
             with Schedule::with_limits (docs/border-exchange.md)",
            in_meters(width),
            in_meters(limits.map_or(0, |l| l.widest_body.into())),
        );
    }
}

fn width<T: Extent + Copy>(bytes: &[u8]) -> i64 {
    value_of::<T>(bytes).map_or(0, |body| 2 * i64::from(body.radius_and_half_segment().0))
}

/// Engine units as text, such as `1.5 m`, without rounding.
pub(crate) fn in_meters(units: i64) -> String {
    let scale = i64::from(crate::units::UNITS_PER_METER);
    let (whole, rest) = (units / scale, format!("{:05}", units % scale));
    match rest.trim_end_matches('0') {
        "" => format!("{whole} m"),
        rest => format!("{whole}.{rest} m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::EntityBuilder;

    crate::define_world_limits!(Small { look: 1.5 METERS, widest_body: 0.00003 METERS });
    crate::define_world_limits!(Huge { look: 21474 METERS, widest_body: 21474 METERS });

    #[test]
    fn the_margin_covers_a_look_and_half_a_body() {
        assert_eq!((Small::LOOK, Small::WIDEST_BODY), (150_000, 3));
        assert_eq!(Small::MARGIN, 150_002);
        assert_eq!(StandardLimits::MARGIN, 6_500_000);
        assert_eq!(Huge::MARGIN, i32::MAX as u32);
    }

    #[test]
    fn the_wider_of_two_bodies_counts() {
        let sphere = |diameter| SphereBody { diameter, mass: 1 };
        let man = Body::capsule(0.5, 9.).unwrap();
        let limits = |widest_body| Limits {
            look: 1,
            widest_body,
        };
        let both = EntityBuilder::new().with(sphere(7)).with(man);
        assert_eq!(limits(100_000).too_wide(both.components()), None);
        assert_eq!(limits(99_999).too_wide(both.components()), Some(100_000));
        // An odd diameter counts whole.
        let odd = EntityBuilder::new().with(sphere(7));
        assert_eq!(limits(6).too_wide(odd.components()), Some(7));
        assert_eq!(limits(7).too_wide(odd.components()), None);
        assert_eq!(limits(1).too_wide(EntityBuilder::new().components()), None);
    }

    #[test]
    fn distances_are_written_in_full() {
        for (units, text) in [(0, "0 m"), (150_000, "1.5 m"), (6_000_001, "60.00001 m")] {
            assert_eq!(in_meters(units), text);
        }
    }
}
