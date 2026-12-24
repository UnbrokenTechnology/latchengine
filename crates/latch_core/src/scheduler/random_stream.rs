//! Random numbers a system may roll, from streams it declares.

use super::key::{mix, Key};
use super::{AccessError, TickInfo};
use crate::math::Rng;
use std::any::TypeId;

/// One reason to roll random numbers, such as critical hits. Define it with
/// [`define_random_stream!`](crate::define_random_stream).
pub trait RandomStream: 'static {
    /// Tells this stream's numbers apart from every other stream's. Never
    /// change it while recordings of the game must still replay.
    const ID: u32;
    const NAME: &'static str;
}

/// Define a random stream: a type with a number of its own.
///
/// A system declares the streams it rolls. `Schedule::build` refuses two
/// streams with one number, and one stream in two systems, because both
/// would roll the same numbers for the same entity.
///
/// ```
/// use latch_core::scheduler::{Key, System};
/// # #[derive(Clone, Copy)]
/// # #[repr(C)]
/// # struct Health(i32);
/// # latch_core::define_component!(Health, "random_stream_example.Health");
///
/// latch_core::define_random_stream!(CriticalHit, 1);
///
/// let combat = System::new("combat")
///     .writes::<Health>()
///     .rolls::<CriticalHit>()
///     .each(|chunk| {
///         let critical_hit = chunk.rolls::<CriticalHit>()?;
///         let health = chunk.write::<Health>()?;
///         for (health, key) in health.iter_mut().zip(chunk.keys()?) {
///             let mut rng = critical_hit.of(*key);
///             health.0 -= if rng.below(100) < 5 { 20 } else { 10 };
///         }
///         Ok(())
///     });
/// ```
#[macro_export]
macro_rules! define_random_stream {
    ($(#[$meta:meta])* $vis:vis $name:ident, $id:expr) => {
        $(#[$meta])*
        $vis struct $name;

        impl $crate::scheduler::RandomStream for $name {
            const ID: u32 = $id;
            const NAME: &'static str = concat!(module_path!(), "::", stringify!($name));
        }
    };
}

/// A stream as a system declared it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DeclaredStream {
    pub id: u32,
    pub name: &'static str,
    pub rust_type: TypeId,
}

impl DeclaredStream {
    pub fn of<S: RandomStream>() -> Self {
        Self {
            id: S::ID,
            name: S::NAME,
            rust_type: TypeId::of::<S>(),
        }
    }
}

/// One stream in one tick, ready to roll for any entity.
///
/// The numbers depend only on (seed, tick, stream, key), so they are the
/// same on any thread, server or replay.
#[derive(Clone, Copy, Debug)]
pub struct Rolls {
    base: u64,
}

impl Rolls {
    /// The stream `S` in this tick, if `system` declared it.
    pub(crate) fn declared<S: RandomStream>(
        system: &str,
        streams: &[DeclaredStream],
        info: &TickInfo,
    ) -> Result<Self, AccessError> {
        if !streams.iter().any(|s| s.rust_type == TypeId::of::<S>()) {
            return Err(AccessError::UndeclaredStream {
                system: system.into(),
                stream: S::NAME,
            });
        }
        Ok(Self::new(info, S::ID))
    }

    fn new(info: &TickInfo, stream: u32) -> Self {
        let tick = mix(mix(info.seed) ^ info.tick);
        Self {
            base: mix(tick ^ u64::from(stream)),
        }
    }

    /// As many random numbers as `key` needs from this stream in this tick.
    /// Take it once per entity and keep rolling: asking again starts over
    /// with the same numbers.
    #[inline]
    pub fn of(&self, key: Key) -> Rng {
        Rng::new(self.base ^ key.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_depend_on_seed_tick_stream_and_key_only() {
        let info = TickInfo { tick: 7, seed: 9 };
        let draw = |info: TickInfo, stream, key| {
            let mut rng = Rolls::new(&info, stream).of(Key(key));
            [rng.next_u64(), rng.next_u64(), rng.next_u64()]
        };
        let first = draw(info, 1, 1);
        assert_eq!(first, draw(info, 1, 1));
        let others = [
            draw(info, 1, 2),
            draw(info, 2, 1),
            draw(TickInfo { tick: 8, ..info }, 1, 1),
            draw(TickInfo { seed: 8, ..info }, 1, 1),
        ];
        for other in others {
            assert!(first.iter().all(|n| !other.contains(n)));
        }
    }

    /// Changing any one bit of what a roll depends on must change about
    /// half of its bits, also for keys, ticks and streams counted from 0.
    #[test]
    fn neighboring_rolls_are_unrelated() {
        const ROLLS: u64 = 20_000;
        let roll = |tick, stream: u64, key| {
            let info = TickInfo { tick, seed: 9 };
            Rolls::new(&info, stream as u32).of(Key(key)).next_u64()
        };
        for (what, bits) in [("tick", 64), ("stream", 32), ("key", 64)] {
            for bit in 0..bits {
                let flip = 1u64 << bit;
                let mut changed = [0u64; 64];
                for n in 0..ROLLS {
                    let (tick, stream, key) = (n % 977, n % 13, n);
                    let other = match what {
                        "tick" => roll(tick ^ flip, stream, key),
                        "stream" => roll(tick, stream ^ flip, key),
                        _ => roll(tick, stream, key ^ flip),
                    };
                    let differ = roll(tick, stream, key) ^ other;
                    for (out, count) in changed.iter_mut().enumerate() {
                        *count += differ >> out & 1;
                    }
                }
                // Six standard deviations either side of half.
                let half = ROLLS / 2;
                assert!(
                    changed.iter().all(|c| c.abs_diff(half) < 430),
                    "{what} bit {bit}: {changed:?}"
                );
            }
        }
    }
}
