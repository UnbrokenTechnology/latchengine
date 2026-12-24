# The same bits on every CPU

Every server and client of a world must compute the same state, whatever CPU, operating system or number of threads it has. This page says what simulation code may use, how that is proven, and what is still floating point.

## The rule

- **Game logic and component values are whole numbers.** 1 unit is 10 micrometres. They add and subtract the way people expect, and a small step does not vanish far from the origin.
- **A relation resolver may use floating point inside**, for the scratch data it makes to solve contacts and links. Solvers multiply, divide and take square roots a lot, where floating point does well. This is a hidden detail: whole numbers go in and whole numbers come out, and no game code sees a float. Otherwise floating point is for the GPU and the screen.
- Where a resolver computes in floating point, it uses only what IEEE 754 defines exactly: `+ - * /`, `sqrt`, rounding, comparing, converting. The result is rounded to a whole number before it is stored, and sums that threads or servers share are sums of whole numbers.
- Never `sin`, `cos`, `exp`, `powi`, `mul_add` and the like, also not when a level is built. They come from the platform's library: over 3.6 million angles, `f64::sin_cos` gave other bits on Windows x86-64 than on macOS arm64. `math::sin_cos_degrees` gives the same bits everywhere; `LevelBox::rotated` and `Body::with_slope_limit` use it.
- Random numbers come from a random stream that a system declares: `define_random_stream!(CriticalHit, 1)`, `System::rolls::<CriticalHit>()`, then `chunk.rolls::<CriticalHit>()?.of(key)`. They are a SplitMix64 hash of seed, tick, stream number and entity, so rollback gets them again, and rolling for a critical hit and for a dodge gives different numbers. Two streams with one number, or two systems with one stream, do not start; rolling an undeclared stream fails the tick. Call `of` once per entity and keep rolling from what it returns: a second call starts over with the same numbers.
- Every machine that runs the simulation holds the seed and can compute these numbers in advance, so they are not for loot tables or anything else worth cheating at.

## The proof

`cargo test -p latch_net --test golden_replay` replays recorded inputs for 1,017 ticks and compares the state hash after every tick with the one in `crates/latch_net/tests/golden`. Inputs come 0 to 16 ticks late in the runs with rollback.

| Recording | What is in it | Runs |
|---|---|---|
| `characters` | the default game: 16 characters and 24 balls among 60 turned boxes | one thread, one server, rollback, 2 and 4 servers with rollback |
| `logic` | walkers, spawns, despawns, random numbers | the same |
| `grains` | 288 grains, order-free solver | the same |
| `mixed` | 150 spheres of mixed sizes and masses, a chain with a heavy ball, a net | one thread, one server, rollback |
| `sand`, `sand_locked` | 864 grains, default solver, without and with locked sleeping | one thread, one server, rollback |

Passed on Windows x86-64 and, except for `logic`, on macOS arm64. `logic` has not been run on macOS since it was recorded, and nothing has been run on Linux.

A change that is meant to change the simulation needs new recordings: run the test once with `LATCH_RECORD_GOLDEN=1`, then without it on the other kind of CPU, and say in the pull request why the bits changed.

## The guard

`crates/latch_core/tests/same_bits_guard.rs` reads the sources of `latch_core`, `latch_net` and `latch_services`. It fails if one calls a function that is not exact, or if floating point appears outside the insides of the resolvers (a list of files) in a function, type or constant that is not on its list. What no longer has floats must come off the lists. It reads text, so it misses a float that is passed on and never named, and it does not read games and examples outside these crates.

## What is still floating point

| Where | Why |
|---|---|
| Both collision solvers (`collision/`), level contacts (`level/geometry.rs`, `motion.rs`, `footing.rs`) | Inside resolvers, as the rule allows. Exact operations, proven above |
| Metres, seconds, degrees and shares (`Fraction`) in `units.rs`, `character.rs`, `level/mod.rs`, `fraction.rs` | Written by people, converted once when something is created |
| `FrameClock::alpha`, `TICK_RATE_HZ`, `TICK_DURATION_SECS`, landing speed for sounds, overlap reports | Display, sound and reports; no step reads them |
| Structs handed to shaders | The GPU needs `f32` |
