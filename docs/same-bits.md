# The same bits on every CPU

Every server and client of a world must compute the same state, whatever CPU, operating system or number of threads it has. This page says what simulation code may use, how that is proven, and what is still floating point.

## The rule

- State is whole numbers. 1 unit is 10 micrometres.
- A step computes in whole numbers only. Floating point is for the GPU, the screen, sound and reports.
- Metres, seconds, degrees and shares that people write are converted once, when something is created. That conversion uses only what IEEE 754 defines exactly: `+ - * /`, `sqrt`, rounding, comparing, converting. `Fraction::new(0.9)` is such a share.
- Never `sin`, `cos`, `exp`, `powi`, `mul_add` and the like, also not when a level is built. They come from the platform's library: over 3.6 million angles, `f64::sin_cos` gave other bits on Windows x86-64 than on macOS arm64. `math::sin_cos_degrees` gives the same bits everywhere; `LevelBox::rotated` and `Body::with_slope_limit` use it.
- Random numbers come from `TickInfo::rng(key)` or `TickInfo::random(key, salt)`. They depend on seed, tick and entity only.

## The numbers

| What | Stored as | Where |
|---|---|---|
| Lengths and offsets in the collision solvers | 1/256 unit in `i64` | `fixed.rs` |
| Directions, shares, moments within a tick there | 1/2^30 in `i64` | `fixed.rs`, `Fraction` |
| Lengths in links, falling clusters and the level | 1/2^24 unit in `i64`, products in `i128` | `fine.rs` |
| Directions and moments there | 1/2^60 in `i64` | `fine.rs` |
| Normals and rotations in level components | billionths in `i32` | `level::NORMAL` |

Results are rounded to the nearest value, halves away from zero, so `f(-v) == -f(v)`. Tests are built with overflow checks; `solver_extremes.rs` and `level_extremes.rs` in `latch_core/tests` run the edges of the world, the highest speeds, the greatest masses and the biggest spheres. Spheres above 40 m, margin included, are refused.

## The proof

`cargo test -p latch_net --test golden_replay` replays recorded inputs for 1,017 ticks and compares the state hash after every tick with the one in `crates/latch_net/tests/golden`. Inputs come 0 to 16 ticks late in the runs with rollback.

| Recording | What is in it | Runs |
|---|---|---|
| `characters` | the default game: 16 characters and 24 balls among 60 turned boxes | one thread, one server, rollback, 2 and 4 servers with rollback |
| `logic` | walkers, spawns, despawns, random numbers | the same |
| `grains` | 288 grains, order-free solver | the same |
| `mixed` | 150 spheres of mixed sizes and masses, a chain with a heavy ball, a net | one thread, one server, rollback |
| `sand`, `sand_locked` | 864 grains, default solver, without and with locked sleeping | one thread, one server, rollback |

Passed on Windows x86-64 and macOS arm64. Linux has not been run yet.

A change that is meant to change the simulation needs new recordings: run the test once with `LATCH_RECORD_GOLDEN=1`, then without it on the other kind of CPU, and say in the pull request why the bits changed.

## The guard

`crates/latch_core/tests/same_bits_guard.rs` reads the sources of `latch_core`, `latch_net` and `latch_services`. It fails if one calls a function that is not exact, or if a float type, literal or conversion appears in a function, type or constant that is not on its list. The list names functions, not files, so a new float fails in a listed file too. What has no floats any more must come off the list.

It reads text, not types: it misses a float that is only passed on and never named. It does not look at games and examples outside these crates.

## What is still floating point

No step reads any of these.

| Where | Why |
|---|---|
| Metres, seconds, degrees and shares in `units.rs`, `character.rs`, `character/walker.rs`, `level/mod.rs`, `fraction.rs`, `math.rs` | Written by people, converted once when something is created |
| `level/report.rs` | Level geometry in units for drawing, tools and tests |
| `collision/penetration.rs`, `penetration_report.rs` | Overlap reports |
| `FrameClock::alpha`, `Game::interpolation_alpha`, `TICK_RATE_HZ`, `TICK_DURATION_SECS` | Display |
| `Landed::metres_per_second` in `feedback.rs`, volumes in `latch_services/settings.rs` | Sound |
| `f32` and `f64` in `ecs/raw_field.rs` | The list of types a component field may have |
| `latch_render`, `latch_runtime`: camera, sticks, structs for shaders | The GPU needs `f32`. Sticks become whole numbers before a step reads them |
