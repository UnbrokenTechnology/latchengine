# Physics performance: shared notes

One file for everyone who works on the plan in [PLAN.md](PLAN.md), people and agents. Read it before you start, write in it before you stop. It is the only place where a result counts as known.

## Rules

1. **Add, do not rewrite.** Append a dated entry to the log at the end; never edit someone else's entry. If an earlier entry is wrong, say so in a new one.
2. **One work item, one owner, one branch.** Claim an item in the table before touching code (branch name, who, date). The table says which files an item owns; do not edit files another open item owns. If you must, write it here first and wait for the other branch to merge.
3. **A number needs its command.** Every time is given with the `physics_bench` line that made it, the machine, the commit, and the `quiet_ms` before and after from the same session (run the baseline again; do not compare with a table from another day: the machines are noisy, see README "Noise").
4. **Say what happened to the hash.** The `hash` column of every scene before and after. Unchanged: say so. Changed: the change alters results, which needs its own reason, the recorded-games check ([same-bits.md](../same-bits.md)) on both CPU types, and an owner's yes before merging.
5. **Same bits everywhere is not negotiable.** No `mul_add`, no fast-math, no `rsqrt`/`rcp` estimates, no reduction whose order depends on thread timing, no table of floats filled at run time from `sin`/`exp`. Integer sums in any order are fine; float sums are not.
6. **Dead ends are results.** An idea that did not pay gets an entry with its numbers, so nobody tries it again.
7. **Do not tune to one scene.** Report all seven cases at 1,000 and 20,000 bodies, one thread and every core, even when the change targets one.

## Work items

Status: `open` (nobody), `claimed`, `in review`, `merged`, `dropped`. The letters are those of PLAN.md.

| Item | Owns these files | Status | Branch | Who | Since |
|---|---|---|---|---|---|
| A pair search, S spatial row order | `collision/order_free/relations.rs`, the copy-out order in `gather.rs` | open | | | |
| B pass kernel | `collision/order_free/solver.rs`, `pair_push.rs`, `light_body.rs` | open, after fixed point lands | | | |
| C sleeping costs nothing | `collision/order_free/tick.rs`, `wake.rs` (+ a new file) | open | | | |
| D tick memory | `collision/order_free/gather.rs`, `body.rs`, `collision/grain_writeback.rs`, `region_resolver.rs` (the `run_order_free` part) | open | | | |
| E links | `collision/order_free/link_groups.rs`, `link_solve.rs` | open | | | |
| F rollback in place | `scheduler/history.rs`, `scheduler/simulation.rs` (`restore_columns`) | open | | | |
| G small worlds on one thread | `collision/order_free/solver.rs` (`TASK`, the pool decision) | open, with B | | | |
| H impact estimate | `collision/order_free/impact.rs` | open, after PR #93 | | | |

B and G share `solver.rs`: one owner, or one after the other. C adds calls in `tick.rs` that D also touches: C first.

## Baseline

Commit `a6abb7e` plus the benchmark (branch `karen/perf-profile`), 21 Dec 2026. Tables: [RESULTS.md](RESULTS.md). Raw lines: `data/`.

## Log

### 2026-12-21, Karen job 9828 (measurement only)

- Built `examples/physics_bench`, the `tick_profile` feature and the tools in `tools/`. No solver code changed; all hashes are those of `a6abb7e`.
- Measured on Kevin (24 logical cores, Windows x86-64, busy with other work at below-normal priority) and on the Mac (M1 Max, load 14 to 25). Results and their noise: RESULTS.md.
- Tried and not possible here: a per-line profile inside a pass. `sample` on macOS reports by symbol and the release build inlines the pass into one; Xcode's `xctrace` is not installed on the Mac; no profiler is installed on Kevin. The split of the solve comes from running the pure `solve` again with fewer passes instead.

### 2026-12-22, Karen job 9947 (experiment: floats inside the default solver's sweeps)

Branch `karen/exp-float-inside-solver`, on `karen/fixed-point-solvers` plus the benchmark of `karen/perf-profile`. Not a plan item: it touches the default solver only (`region_solve.rs`, a new `float_kernel.rs` and `real.rs`), no file of items A to H. Design, rules and risks: [../float-inside.md](../float-inside.md). Raw lines: `data/float-inside/`.

- What: `ResolverConfig.kernel` = `Fixed` (as before), `F32` or `F64`. With a float kernel the region's sweeps run in floats that hold only offsets from each grain's own whole-number start; results are rounded once to 1/256 unit when the sweeps end. Only `+ − × ÷` and the square root. No `mul_add`, no fast-math, no `rsqrt`.
- Hash: `Fixed` is unchanged (`default_solver_unchanged` and `golden_replay` pass with the flag off). `F32` and `F64` each give their own hashes: different results by design, so recorded games of one kernel do not replay on another.
- Same bits: every hash below is the same for 1, 2 and all threads, and the same on Kevin (Windows x86-64, 24 threads) and the Mac (arm64, 10 threads): silo 10k and 100k, pile 5k, 10k and 100k (359 warm-up ticks + 30), and the recorded hashes of `tests/float_inside.rs` (recorded on the Mac, pass on Kevin). No fused multiply-add in the generated code of either target (`tools/float_asm_check.py`). Linux: not run, no machine.
- Commands, commit `bba0be3`, Kevin, all three kernels in the same session:
  - `cargo run --release -p latch_core --example region_resolver_bench -- 10000 100000 --threads 1,2,0 --repeats 3` and `-- 1000000 --threads 1,0 --repeats 2`
  - `cargo run --release -p latch_core --example physics_bench -- curve --scenes pile --sizes 5000,10000,100000 --threads 1,2,0 --solvers default,default_f32,default_f64,order_free --ticks 30 --repeats 3` and the same at 100000 with `--iterations 1`, `5`, `10`

| Kevin, `quiet_ms` | Fixed | F32 | F64 |
|---|---|---|---|
| Silo, settled and awake, 100k, 1 thread | 188 | 97 | 102 |
| same, 24 threads | 16.2 | 8.1 | 20.2 (disturbed run; 1M says 0.69 of fixed) |
| Silo, settled and awake, 1M, 1 thread | 2014 | 1059 | 1076 |
| same, 24 threads | 134 | 80 | 93 |
| Silo, settled and awake, 10k, 1 / 24 threads | 18.3 / 3.3 | 9.2 / 1.9 | 9.7 / 2.0 |
| Pile, awake, 100k, 1 thread | 370 | 343 | 351 |
| same, 24 threads | 23.1 | 20.9 | 21.3 |
| Pile, awake, 10k, 1 / 24 threads | 36.5 / 5.7 | 34.8 / 5.1 | 36.6 / 5.2 |
| Silo, falling, 1M, 1 / 24 threads | 234 / 36.0 | 262 / 34.6 | 232 / 36.2 |
| Silo, asleep, 1M, 1 / 24 threads (2 repeats) | 130 / 30.6 | 195 / 28.9 | 186 / 31.1 |
| Pile, asleep, 100k, 1 / 24 threads | 17.0 / 3.2 | 17.0 / 3.2 | 17.0 / 3.3 |

- The gain depends on the scene. Where every listed contact is pressed (the silo), the sweeps cost half. In the loose pile of `physics_bench` they cost about a tenth less: by `--iterations` 1 / 5 / 10 at 100k on one thread, fixed 160 / 255 / 379 ms and `f32` 162 / 244 / 355 ms, so one sweep costs 24 ms in whole numbers and 21 ms in `f32`, and 160 ms of the tick is not sweeps at all.
- `f32` against `f64`: within noise of each other on Kevin. The kernel is scalar code (a Gauss-Seidel sweep reads what the grain before wrote), so the narrower type buys no vector width.
- Not better: nothing asleep or falling got faster. One thread on the 1M sleeping silo measured slower with floats (2 repeats, noisy; the float copies of each region are made even when nothing in it is awake). Not followed up.
- Not covered: the order-free solver and the level code (stairs) have no float kernel.
- Results against whole numbers (`cargo test --release -p latch_core --test float_inside -- --ignored --nocapture`, identical output on both machines): one tick from the same state differs in 2 to 16 % of the grains by at most 47 units (a grain is 2,000); a column of 200 at 4 times gravity never closes below touching with any kernel; a 20-row pyramid stands (worst overlap 0.50 % for all three); poured piles end 16.4 to 16.9 diameters high against 16.4, worst overlap 4.2 to 4.4 % against 3.5 %. A pile where a few grains never fall asleep happens with every kernel (1 of 6 piles in whole numbers, 2 of 6 with each float type).
- Test suite (`cargo test --workspace --lib --bins --tests`), Kevin: flag off 404 passed, 0 failed; `float_inside` 401 passed, 3 failed; `float_inside_f32` 398 passed, 6 failed. The failures are the two recorded-hash tests (`default_solver_unchanged`, `golden_replay`: different results by design) and tests in `locked_sleeping` whose shared pile did not fall fully asleep in 2,000 ticks (the luck of the pile, see the line above).
- Dead end, the Mac (arm64, load 12 to 28), `physics_bench -- curve --scenes pile --sizes 20000 --threads 1 --solvers default,default_f32,default_f64 --ticks 30 --repeats 5` with `--iterations 1` and `10`, `--order shuffled` and `spatial`: row order changes nothing for the default solver (fixed 40 / 100 ms shuffled, 40 / 100 ms spatial; `f32` 43 / 94 and 42 / 95), so the small gain in the loose pile is not a matter of cache misses. One sweep: 6.7 ms in whole numbers, 5.7 ms in `f32`. Guess, not measured: most listed pairs of a loose pile are not pressed, and leaving early costs the same in both kernels.
