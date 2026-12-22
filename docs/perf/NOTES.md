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
