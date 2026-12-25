# Physics cost: how to measure it

What a physics tick costs, where the time goes, and what rollback adds. What to do about it: [PLAN.md](PLAN.md).

## Run it

```sh
# ms per tick by scene and body count (CURVE lines)
cargo run --release -p latch_core --example physics_bench -- curve
# where one order-free tick goes (PROFILE lines); needs the timing feature
cargo run --release -p latch_core --example physics_bench --features tick_profile -- profile
# what rollback adds, through Game (ROLLBACK lines)
cargo run --release -p latch_core --example physics_bench -- rollback
```

Options, all modes: `--scenes pile,mixed,slide,logs,sparse,strewn`, `--sizes 100,1000,5000,20000,100000`, `--threads 1,0` (0 = every logical core), `--ticks 50`, `--repeats 3`, `--solvers order_free,default`, `--order shuffled|spatial`, `--iterations 10`, `--reach 16`.

To compare a change: run the same line before and after and compare `quiet_ms` (see "Noise"). The `hash` column must not change unless the change is meant to change results; it is the same on every thread count (the run stops if it is not).

## Scenes

All are spheres: the engine has no other shape yet. Lengths are engine units (a usual sphere is 2,000 wide), gravity is 50 units per tick².

| Name | What it is | Measured when |
|---|---|---|
| `pile` | Equal grains poured into a box about twice as wide as deep, settled with sleeping on. Gives two cases: `pile_asleep` (as it lies; a few grains may still be awake, see the `asleep` column) and `pile_awake` (the same pile with sleeping off: a resting pile that is solved in full) | after up to 1,500 ticks, when 99.5% sleep |
| `mixed` | The scene of `tests/order_free_cost.rs`: spheres of eight sizes, masses 1 to 1,280, falling into a box, sleeping off. At 20,000 it is that test | after 150 ticks |
| `slide` | Rock slide: the same mixed rocks heaped at the top of a 30° slope (gravity is turned, the floor is a wall of the box), let go, sleeping on | after 100 ticks, while the sheet moves (`speed` column) |
| `logs` | Rolling logs: two thirds of the spheres are "logs" of four linked spheres (4,000 wide, mass 190 each) lying across a 20° slope three high; the rest are light grains strewn below them. No capsules or rotation exist yet, so a log bends at its joints | after 60 ticks, logs among the grains |
| `sparse` | Scattered bodies, all moving, eight diameters apart in a closed box without gravity: almost no contacts | after 10 ticks |
| `strewn` | Things lying about: bodies asleep on the floor three diameters apart, one in twenty sliding among them | after 5 ticks |

Every scene is warmed up once, with the order-free solver at its defaults on every core, and the state kept. Each measurement starts from that state: `3 + ticks` ticks, the first three thrown away, `repeats` times. The solver gives the same bits whatever the thread count, so every repeat and every thread count times the same ticks. The default solver is measured from the same state on the scenes it can run (equal spheres, no links).

Rows are created in a shuffled order (`--order shuffled`), as after entities came and went: neighbors in space are far apart in memory. `--order spatial` creates them cell by cell instead and shows what memory order is worth without changing the solver.

Sizes come from whole-number arithmetic only, so every machine builds the same scene.

## Columns

`CURVE`: `median_ms` is the middle tick (of the middle repeat of each tick); `worst_ms` the slowest single tick of any repeat (it includes whatever else the machine did); `worst_tick_ms` the most expensive tick with the noise taken out (the fastest repeat of each tick, the slowest tick); `quiet_ms` the fastest repeat of each tick, middle tick; `noise_pct` how far the slowest repeat of a tick is above the fastest, middle tick; `alloc_kb_per_tick` and `allocs_per_tick` what the tick asks the allocator for (a counting allocator in the benchmark); `pairs` the contact pairs listed in the last tick; `asleep` the bodies asleep after it; `speed` the average speed in units per tick.

`PROFILE` (order-free solver): ms per step of the tick in the order they run, from `collision::tick_profile::profiled_tick`, a copy of `OrderFreeTick::run` with a clock between the steps. The benchmark checks that it gives the engine's bits before it trusts it. `order_ms` is the sorting of the bodies into cell order. `solve_setup_ms`, `solve_estimate_ms`, `solve_first_last_ms` and `solve_middle_ms` split the solve by running it again with no passes, with no estimate, and with two passes: the solve is a pure function of the tick's bodies. `SIZES` gives the bytes of the solver's records.

`ROLLBACK`: `tick_ms` is `Simulation::tick`, `step_ms` is `Game::step` with nothing late (the tick plus keeping its start), `keep_ms` is `History::record` alone, `back1_ms`/`back16_ms` are `History::rewind` by 1 and 16 ticks, `lateN_ms` is a `Game::step` that first goes back N ticks and runs them again.

## Noise

- Other programs on the machine easily move a number by 10 to 20%. To compare a change, build both versions, run them in turns at least five times, and compare the fastest and the middle runs.
- `quiet_ms` is the best number to compare; `median_ms` is what a tick took on a machine that is doing other things.
- `worst_ms` is the machine, not the solver, unless `worst_tick_ms` is high too.
- On every core, body counts under about 2,000 can be slower than on one thread: read the one-thread column there.

## Profile by sampling (macOS)

```sh
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release -p latch_core --example physics_bench
./target/release/examples/physics_bench curve --threads 1 --scenes mixed --sizes 5000 --ticks 400 --repeats 1 --solvers order_free &
sleep 9; sample $! 10 1 -mayDie -file mixed5000.sample.txt
python3 docs/perf/tools/sample_by_function.py mixed5000.sample.txt
```

`sample` works by symbol, and a release build inlines a whole pass into one symbol, so this cannot split a pass. It shows what the step timers cannot: the time inside the allocator and in memset/memmove.
