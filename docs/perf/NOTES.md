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
| B pass kernel | `collision/order_free/solver.rs`, `pair_push.rs`, `light_body.rs`, new `pair_pass.rs` | in review | `karen/perf-pass-kernel` (on `karen/fixed-point-solvers`) | Karen job 9942 | 2026-12-21 |
| C sleeping costs nothing | `collision/order_free/tick.rs`, `wake.rs`, new `active.rs` | in review | `karen/perf-sleeping-bodies` (on `karen/63-impact-record`) | Karen job 9925 | 2026-12-21 |
| D tick memory | new `collision/order_free/memory.rs`, `gather.rs`, `body.rs`, `collision/grain_writeback.rs`, `region_resolver.rs` (the `run_order_free` part) | in review | `karen/perf-tick-memory` (on `karen/perf-sleeping-bodies`) | Karen job 9927 | 2026-12-21 |

| C sleeping costs nothing | `collision/order_free/tick.rs`, `wake.rs`, new `active.rs` | claimed | `karen/perf-sleeping-bodies` | Karen job 9925 | 2026-12-21 |
| D tick memory | `collision/order_free/gather.rs`, `body.rs`, `collision/grain_writeback.rs`, `region_resolver.rs` (the `run_order_free` part) | open | | | |


| A pair search, S spatial row order | `collision/order_free/relations.rs`, new `cell_order.rs` and `pair_grid.rs`, the copy-out order | claimed | `karen/perf-pair-search-order` | Karen job 9926 | 2026-12-21 |

| A pair search, S spatial row order | `collision/order_free/relations.rs`, new `cell_order.rs` and `pair_grid.rs`, the copy-out order | in review | `karen/perf-pair-search-order` | Karen job 9926 | 2026-12-21 |
| B pass kernel | `collision/order_free/solver.rs`, `pair_push.rs`, `light_body.rs` | open, after fixed point lands | | | |
| C sleeping costs nothing | `collision/order_free/tick.rs`, `wake.rs` (+ a new file) | open | | | |
| D tick memory | `collision/order_free/gather.rs`, `body.rs`, `collision/grain_writeback.rs`, `region_resolver.rs` (the `run_order_free` part) | in review | `karen/perf-tick-memory` | Karen job 9927 | 2026-12-21 |
| E links | `collision/order_free/link_groups.rs`, `link_solve.rs` | open | | | |
| F rollback in place | `scheduler/history.rs`, `scheduler/simulation.rs` (`restore_columns`) | open | | | |
| G small worlds on one thread | `collision/order_free/solver.rs` (`TASK`, the pool decision) | passes only: in review with B; the rest of the tick open | `karen/perf-pass-kernel` | Karen job 9942 | 2026-12-21 |
| H impact estimate | `collision/order_free/impact.rs` | open, after PR #93 | | | |

B and G share `solver.rs`: one owner, or one after the other. C adds calls in `tick.rs` that D also touches: C first.

## Baseline

Commit `a6abb7e` plus the benchmark (branch `karen/perf-profile`), 21 Dec 2026. Tables: [RESULTS.md](RESULTS.md). Raw lines: `data/`.

## Log

### 2026-12-21, Karen job 9828 (measurement only)

- Built `examples/physics_bench`, the `tick_profile` feature and the tools in `tools/`. No solver code changed; all hashes are those of `a6abb7e`.
- Measured on Kevin (24 logical cores, Windows x86-64, busy with other work at below-normal priority) and on the Mac (M1 Max, load 14 to 25). Results and their noise: RESULTS.md.
- Tried and not possible here: a per-line profile inside a pass. `sample` on macOS reports by symbol and the release build inlines the pass into one; Xcode's `xctrace` is not installed on the Mac; no profiler is installed on Kevin. The split of the solve comes from running the pure `solve` again with fewer passes instead.

### 2026-12-22, item 1 (B, the pass kernel), Karen job 9942

Branch `karen/perf-pass-kernel`, on `karen/fixed-point-solvers` (PR #100, `fcde183`) with `karen/perf-profile` merged in (`5abca00`; the benchmark compiled unchanged). Tables: RESULTS.md, the two sections at the end. Raw lines: `data/2026-12-21-fixed-point/` (before) and `data/2026-12-22-pass-kernel/` (after).

**The new baseline, after fixed point** (`5abca00`, Kevin, median ms per tick, 20,000 bodies, 1 thread / 24 threads; float in brackets): `pile_awake` 183 / 18.5 (171 / 17.1), `mixed` 421 / 50.0 (297 / 36.9), `slide` 337 / 40.4 (254 / 33.3), `logs` 149 / 79 (95 / 73), `pile_asleep` 31.5 / 7.8 (30.9 / 7.8). The passes are 78 to 86% of a dense tick on one thread and 54 to 75% on 24. A pass costs 174 ns per pair for equal spheres and 358 to 438 ns where masses differ or links hold: there the light bodies' search (`light_body::balance`) is more than half of the work. Compare with this, not with the float tables.

**What was measured** (the same session for before and after is not possible on Kevin: a run waits 10 to 40 minutes for a build slot; before and after are hours apart, each line run once with 3 repeats. The `default` solver, which this branch does not touch, moved between the two sessions: 26 of its 32 lines by 0.92 to 1.11 times, the other six by 0.45 to 1.48. Read anything inside 0.9 to 1.1 as no change):
`cargo run --release -p latch_core --example physics_bench --features tick_profile -- curve --sizes 1000,5000,20000,100000 --ticks 30 --repeats 3`, the same with `profile --sizes 1000,20000`, and `curve --scenes mixed --sizes 1000000 --ticks 3 --repeats 1 --solvers order_free`. Curve and profile: commit `f483b52`. The one commit after it only drops a scan. The line of 1,000,000 bodies: commit `2818538`.

**The hash:** unchanged in all 88 lines of the curve run (7 scenes, 4 sizes, both solvers, 1 and 24 threads) and at 1,000,000 bodies. Every change of this branch gives the same bits as #100; the recorded games (`golden_replay`) replay unchanged on Kevin (x86-64) and on the Mac (arm64).

**Quiet ms, #100 to this branch** (curve run, 20,000 bodies; 100,000 in brackets):

| Scene | 1 thread | 24 threads |
|---|---|---|
| pile_awake | 164 to 132, 1.24 times (1431 to 869, 1.65) | 17.4 to 14.7, 1.19 (87.9 to 90.8, 0.97) |
| mixed | 393 to 328, 1.20 (2596 to 1869, 1.39) | 49.0 to 38.9, 1.26 (229 to 204, 1.12) |
| slide | 321 to 245, 1.31 (2395 to 1627, 1.47) | 39.0 to 32.3, 1.21 (237 to 185, 1.28) |
| logs | 140 to 108, 1.30 (956 to 734, 1.30) | 75.8 to 70.7, 1.07 (383 to 361, 1.06) |
| pile_asleep | 29.2 to 28.1, 1.04 (196 to 160, 1.22) | 7.47 to 8.29, 0.90 (42.6 to 41.0, 1.04) |
| sparse | 10.2 to 11.1, 0.92 (57.6 to 62.2, 0.93) | 5.50 to 5.72, 0.96 (20.0 to 23.3, 0.86) |
| strewn | 13.2 to 12.8, 1.03 (67.8 to 71.7, 0.94) | 7.03 to 6.23, 1.13 (24.8 to 25.1, 0.99) |

`mixed` at 1,000,000 bodies: 39,962 to 26,680 ms on one thread (1.50 times), 3,862 to 2,750 ms on 24 (1.40). At 1,000 bodies: `pile_awake` 1.4 times on one thread and 1.7 on 24, the others 1.0 to 1.4. The passes alone (profile run, 20,000 bodies, one thread): `pile_awake` 174 to 92 ns per pair and pass, `mixed` 431 to 303, `slide` 358 to 252, `logs` 438 to 333. `pile_awake` at 20,000 on one thread was 112 quiet ms in two earlier runs of this branch (1.46 times); the 132 above is from a busier hour.

**What was built:**

1. One visit per pair per pass (`order_free/pair_pass.rs`, new). A table of the tick's pairs is built once (`PairTable`: the two bodies and their flags in 12 bytes, what no pass changes in 56). Each pass visits every pair once, on all threads, and leaves what it found (`Found`: 2 bytes of flags, 112 bytes of pushes per pair); then every body adds up its shares (`solver::relax`). The two sides are exact mirrors in integers; `one_visit_per_pair_gives_the_bits_of_two` compares with the old loop from each side, kept under `cfg(test)` (`relax_from_one_side`, and the one-sided arithmetic in `pair_push.rs`).
2. Less arithmetic per visit: a pair that overlaps from the start shares one normal for place and momentum; a contact whose motion is the same for both is worked out once; equal weights share in halves without a division; `together` works out each dot product once for both wishes and shifts where nothing shares a wish.
3. Light bodies (`light_body.rs`): the mass ratio by a 64-bit division instead of a 128-bit one (range proof in the comment, test at the extremes), none for a contact that does not rest; the search (`balance`) keeps what is missing at each plane from one step to the next.
4. Memory kept from tick to tick (`PassMemory`: the table, `Found`, the two `Press` arrays).
5. Sleepers: while no body is struck, a pair of two sleepers gets no row in the table and a sleeper among sleepers returns at once. The first strike builds the table again with every pair.

**For the other items:**

- **D (tick memory, job 9927):** `PassMemory` lives in a `static` pool in `pair_pass.rs` (`take` / `give_back`, at most 4 kept) only because `solve` had no memory argument here. Move its three fields into your `SolveMemory` and delete the pool: `solver::solve_in(scene, passes, reach, visits, &mut PassMemory)` already takes the memory as an argument. Your `presses` and mine are the same two arrays (`pair_pass::empty_presses` empties the first on all threads). `PassMemory::garbage` and the tests that use it (`what_an_earlier_tick_left_in_memory_is_never_read`, and inside `one_visit_per_pair_gives_the_bits_of_two`) hand `solve_in` garbage of the wrong size: keep them, pointed at your struct. The top of `solve` (the two `PassState` vectors) is unchanged here, so the conflict with your change should be the `PassMemory` lines only.
- **A and S (pair search, job 9926):** one line added to `relations.rs`: `Relations::other(entry) -> u32` (the body at the other end of an entry). The table reads `relations.first`, `of`, `mirror`, `other`, nothing else. Bodies in cell order help the visits directly: a pair reads two `PassState`s (136 bytes each) by index.
- **C (sleeping):** what a sleeping pile still pays in the solve: `PairTable::build` reads `asleep` of every body and both ends of every relation each tick (20,000 sleeping bodies: the passes are 0.53 to 1.27 ms on 24 threads and 6.6 to 4.8 ms on one), and `relax` is still called for every body. `PairTable::among_sleepers(i)` and `left_out(i, j)` are the two questions an active set answers better. `build(scene, with_sleepers)` takes whether pairs of two sleepers get rows.
- **H (estimate):** not touched. In `mixed` on 24 threads it is now about 5 of 38 ms.
- **G:** a parallel step on Kevin costs about 0.1 ms on 24 threads before it does any work (the threads are woken). A sleeping pile of 5,000 went from 2.6 to 3.8 ms when each pass had one more parallel step that did nothing. Count the steps, not only the work.
- **profile.rs:** `solve`'s signature is unchanged. The step "set-up" (a solve of 0 passes) does not build the table; the build is inside "passes".

**Dead ends:**

- A first table with one 144-byte record per pair, written whole in every pass, was 1.66 times faster on one thread but slower on 24 (0.78 to 0.92): the passes are bound by memory there. Flags apart from the rest and 32-bit normals and shares (proof and test: `narrow_fields_hold_the_extremes`) brought 24 threads back to even; keeping the memory between ticks brought the gain.
- "A small world stays on one thread" (item G) by a count of pairs and bodies: 20,000 sparse bodies went from 0.36 to 3.1 ms for the passes on 24 threads, and nothing was gained at 1,000. Removed. What is left of G: the passes run on the calling thread up to 512 bodies and 1,024 pairs, the table is built there up to 16,384 entries and bodies together.
- A count of the calls in `mixed` (per-thread counters, not committed): 1.16 searches per light body and pass, 2.5 rounds per search, 3.9 slope evaluations per round, 4 heavier neighbours per body. No single division is the cost; it is the number of evaluations.

**Open:**

- `sparse` and `strewn` (few pairs) are probably a little slower: 16 lines of the curve run from 0.75 to 1.13 times, half of them under 0.93 (at 5,000 bodies on one thread `sparse` 1.77 to 2.12 ms in three runs). In the profile run the passes cost 0.2 to 0.9 ms more per tick at 20,000 bodies (2.89 to 3.76 ms on one thread, 0.40 to 0.60 on 24). Not found where: the table's build reads every body once, which explains a part.
- `logs` on 24 threads does not gain (links are solved on one thread: item E). `pile_awake` at 100,000 on 24 threads does not gain either (0.97): there the pair search and memory weigh more than the passes.

**Not done:** step 3 of B (the contact arithmetic of several pairs side by side, SIMD). The visit now reads a compact row per pair, which is the layout that step needs, but the products are 64-bit with 128-bit steps in `first_touch` and `unit`, so it first needs a proof that 32-bit lanes with 64-bit products hold them. The light bodies' search is the larger share where masses differ and is the better next target: fewer evaluations per search.

### 2026-12-21, item 2 (C, sleeping bodies), Karen job 9925: the design, and what I touch

**What it does.** `tick.rs::solve_bodies` no longer searches and solves every body:

1. If nothing moves, wakes or is linked, the tick returns before any set-up (before: a full solve over an empty pair list, 7 ms at 20,000 bodies on 24 threads).
2. Otherwise it solves the *active set* (new `active.rs`): every body that is not still, plus the still ones within a few neighbour steps of them. Those are compacted into a short body list; `Relations::find`, `solve`, `find_woken` and `finish` run on that list unchanged. Every other body is written back as it is.

**Same bits as the full solve, by construction, not by tolerance.** The argument is at the top of `active.rs`. In short: an unstruck sleeper skips every neighbour that began the tick still (`solver::relax`), so leaving such neighbours out changes nothing for it; a sleeper is struck only by a body that began the tick awake, so a strike ends one step from an awake body; the impact estimate and the support wave reach farther and get their full reach as steps (`impact_reach + 1`, `iterations`) in ticks where they can run. After the solve the outermost layer is checked (`Active::widen`): if one of its bodies was struck, the set grows and the tick is solved again. With the default two steps that check cannot fail in a world of equal masses; it is the safety net.

**Files outside C's list, all small:**

- `link_groups.rs` (item E, nobody on it now): two new methods, `is_empty` and `renumber` (maps the body indices of the groups to those of the compacted list). No existing line changed.
- `relations.rs` (item A): `Relations::none` removed (5 lines). It was only used by the old all-still shortcut and would now be dead code. **Item 3: if you rewrote around it, drop it too.**
- `wake.rs` (mine): `overlap` is now `pub(super)`.
- `profile.rs` (the benchmark's timed copy of the tick): follows the new flow. Choosing and compacting the set is counted in `still_scan_ns`; no column added or renamed.

**For item 3 (A, S):** I call `Relations::find(&part, &links, params)` on a *part* of the bodies, in ascending index order, so your cell order carries over to the part. I need nothing else from `relations.rs`. `active.rs` has its own small grid over the still bodies only (`Grid`); it must find a superset of your pairs, and a unit test compares it with `Relations::find`: if the pair test (`paths_come_close`) ever gets wider, that test must still pass.
**For item 4 (D):** `solve_bodies` now takes `links` by value and ends in `solve_part`; your extra memory parameter goes through `solve_part` to `solve_related`. The part's `Vec<Body>`, the `at_rest` output and the grid in `active.rs` are fresh allocations per tick: candidates for your kept buffers. `gather_bodies` and `write_back` still touch every body, asleep or not: with this change they are most of what a sleeping world costs (see the numbers below), so that is now yours to win.
**Merge order:** all three branches change `tick.rs`. Mine rewrites the middle of it (`solve_bodies` down to the tests); item 3 adds one call in `run` and item 4 one parameter, so merging mine first and re-applying those two small changes is the cheap order (the table above already says "C first").

**What a game sees.** No state changes. `ResolverStats::contacts` now counts the pairs among the bodies that were searched, not all pairs of the world (a pair of two sleepers far from anything awake is no longer listed). `grains`, `asleep`, `woken` are as before.

**Found on the way, not changed:** when *nothing* moves, a sleeper lying deeper in a still immovable body than the rest allowance stays asleep (today's shortcut); as soon as any body anywhere moves, `find_woken` wakes it. That jump exists on the base commit; I kept it bit for bit (test `a_sleeper_pressed_into_a_still_immovable_wakes_only_if_something_moves`). Making it local would change results.

**Dead ends:** (a) an active set by distance from awake bodies: in `strewn` everything is within a few diameters of something awake, nothing is saved. (b) Following connected groups of sleepers, or a fixed `copy_hops` (59) steps: takes in whole piles. (c) A wider first guess for fast bodies ("a hard hit travels through several sleepers in one tick"): it does not; a sleeper skips whatever began the tick still, so a strike travels one body per tick outside the impact estimate. Removed.

### 2026-12-22, item 2 (C, sleeping bodies), Karen job 9925: the numbers

Measured again on 22 Dec after the rebase onto #93 (whole-number solver); the figures from before it are gone from this entry. `199e2bc` (#93) against `cf4b98f`, Kevin, the builds in turn, `quiet_ms`, the faster of two rounds. Commands, all rows and the spread: RESULTS.md, "Item C"; raw lines in `data/2026-12-22-restack/`.

| 20,000 bodies | 1 thread, before | after | 24 threads, before | after |
|---|---:|---:|---:|---:|
| pile_asleep | 29.7 | 3.06 | 9.58 | 3.33 |
| strewn (93% asleep) | 15.2 | 4.03 | 8.00 | 4.25 |
| sparse (2% asleep) | 13.7 | 13.8 | 7.21 | 7.16 |
| pile_awake | 122 | 124 | 16.7 | 16.9 |
| mixed | 374 | 368 | 48.5 | 47.5 |
| slide | 305 | 301 | 66.0 | 65.4 |
| logs | 113 | 118 | 71.5 | 70.9 |

- **Hash:** unchanged in all 44 cases, on 1 and 24 threads. The recorded games replay unchanged on x86-64 and arm64.
- **With #93, what the active set had to learn:** a record lets a push go on through sleepers in the same tick, so in a tick where any record exists the set reaches `impact_reach + 1` steps, not two. The argument at the top of `active.rs` is written for that; `the_active_set_gives_the_full_solve_of_a_held_push` compares with the full solve.
- A world where nothing moves at all (pile_asleep at 1,000): 0.239 to 0.023 ms on one thread, 0.400 to 0.023 on 24.
- **Bodies that fit a budget** (1 thread / 24 threads, interpolated between 5,000 and 50,000): pile_asleep in 4 ms under 5,000 / 7,400 before, 23,000 / 19,000 after; strewn in 4 ms 6,900 / 9,500 before, 22,000 / 18,000 after. Both take over 50,000 in 16 ms now.
- **What is left of a sleeping world's tick** at 20,000 bodies (3 to 4.5 ms, on one thread): copying every body out of the world 1.2 to 1.8 ms (item D), choosing the active set 0.8 to 1.1 ms, pair search and solve of the few bodies near a mover 0.7 to 1.1 ms together. Not done: keep the still bodies' grid from tick to tick or build it on all threads; do not copy sleeping bodies out of the world at all.
- `sparse` gains nothing: 2% of it sleeps, and below one still body in eight the active set is not tried (`Tuning::worth`). The threshold is a guess, not tuned: between 2% and 93% asleep I have no scene.
- **`same_bits_guard` refuses floating point in a new simulation file.** My first version measured distances in `f64` (only to choose a superset, never a result); the guard test failed in the workspace run. The nearness test is now whole numbers (`i128`).
- **A measuring trap, for everyone who benchmarks two source trees in one `kevin_build` run:** cargo names the build files of two checkouts of the same workspace alike, and `kevin_build` sets `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` to one cache folder. Building the base from a copy inside the worktree with only `--manifest-path` (or `--target-dir`) made cargo call the second tree "fresh" and run the first tree's program: "after" was the base, to the last allocation count. Set both variables to a folder of its own for the second tree (`ab.sh` does). The sign to look for: `alloc_kb_per_tick` and `allocs_per_tick` on one thread equal to the decimal.
- Also: a `kevin_build` client that is killed while it waits for a slot keeps the worktree's lock on Kevin until its wait would have ended (up to `--wait` seconds); every new run from that worktree gets exit 75 at once until then.

### 2026-12-21, item 4 (D, tick memory), Karen job 9927: what I am about to touch

- New file `order_free/memory.rs`: `TickMemory`, the buffers a tick needs, owned by `RegionResolver` and passed to `OrderFreeTick::run` as one more argument.
- Files outside D's list, small changes only: `solver.rs` (the allocating lines at the top of `solve`; `Solved` borrows its two arrays), `impact.rs` (scratch arrays, if the breakdown shows they matter), `tick.rs` (passes the memory on), `profile.rs`. I do not touch `relations.rs`, `wake.rs` or the link files.
- For item 3 (A and S): `gather_bodies` will still fill `bodies` in storage order, but on all threads and into a kept buffer. If you copy in cell order, keep the function's signature in mind and change the order only.
- For item 2 (C): `tick.rs` gets one more parameter in `run`, `solve_bodies` and `solve_related`; nothing else moves there.

### 2026-12-21, item 4 (D, tick memory), Karen job 9927: what the set-up share is made of

Measured with the float solver, before the rebase, and not again. Before any change: `fc34c77` plus `tools/setup-breakdown.patch` (extra timers and a `setup` mode; apply it to that commit to measure again), Kevin, 24 threads, 20,000 bodies, quiet ms:
`cargo run --release -p latch_core --example physics_bench --features tick_profile -- setup --sizes 20000 --ticks 30 --repeats 3`. Raw lines, also for one thread: `data/2026-12-21-tick-memory/setup-before.log`.

| Part | pile_awake | pile_asleep | sparse | strewn | slide | logs | mixed |
|---|---:|---:|---:|---:|---:|---:|---:|
| whole tick | 15.55 | 7.45 | 5.77 | 6.22 | 26.67 | 66.20 | 33.73 |
| two `Press` arrays: zero the first | – | – | – | – | 1.62 | – | 1.45 |
| copy it into the second | – | – | – | – | 1.63 | – | 1.33 |
| free both | – | – | – | – | 0.61 | – | 0.79 |
| two `PassState` arrays: build the first | 0.41 | 0.54 | 0.58 | 0.59 | 0.47 | 0.48 | 0.55 |
| copy it into the second | 0.60 | 0.65 | 0.42 | 0.44 | 0.41 | 0.38 | 0.71 |
| `gather_bodies` into a new vector | 0.83 | 0.81 | 0.91 | 0.93 | 0.92 | 0.89 | 0.86 |
| (the same into a vector used before) | 0.29 | 0.27 | 0.30 | 0.28 | 0.30 | 0.30 | 0.31 |
| free everything at the end | 0.31 | 0.25 | 0.27 | 0.28 | 0.36 | 0.69 | 0.35 |
| **set-up in all** (new minus used vector for gather) | 1.86 (12%) | 1.99 (27%) | 1.89 (33%) | 1.95 (31%) | 5.73 (21%) | 2.13 (3%) | 5.74 (17%) |

- These steps run on one thread, so they take about as long with 1 thread (1.6 to 7.5 ms) and weigh most with 24.
- `gather` costs three times as much into new memory as into memory used before: the difference is the system handing over fresh pages.
- **The impact estimate** (7.79 ms in mixed, 3.06 in slide) is mostly not set-up. Its arrays per body cost 0.04 ms. Its steps: strikes 0.35, fronts 2.44, groups 4.02, of which 1.95 is solving. The fronts and groups steps make about 32,000 small allocations per tick; what those cost is not measured apart, only the before/after of the whole step can show it.
- Not in this item: the vectors of `Relations` (item 3) and of the link groups (E), part of "free everything at the end".

### 2026-12-22, item 4 (D, tick memory), Karen job 9927: done, in review

Measured again on 22 Dec after the rebase onto #103 (whole-number solver); the figures from before it are gone from this entry.

- `RegionResolver` owns a `TickMemory` (`order_free/memory.rs`): bodies, both `PassState` arrays, the marks of the impact records, results, the arrays of the impact estimate, and #106's `PassMemory` (its table of pairs, what a pass finds, both `Press` arrays). #106's own static pool is gone. `gather_bodies` runs on every thread.
- **Hash: unchanged** in all 44 cases (seven scenes at 1,000 and 20,000 bodies, the sleeping scenes also at 5,000 and 50,000; 1 and 24 threads). The recorded games replay unchanged on x86-64 and arm64.
- 20,000 bodies, 24 threads, quiet ms, the faster of two rounds taken in turn, Kevin, `cf4b98f` to `d037bd4`: pile_awake 16.9 to 12.3, pile_asleep 3.33 to 1.49, sparse 7.16 to 3.11, strewn 4.25 to 2.44, slide 65.4 to 57.7, logs 70.9 to 67.2, mixed 47.5 to 41.7. One thread: pile_asleep 3.06 to 1.28, sparse 13.8 to 10.1, strewn 4.03 to 2.24; the dense scenes 1 to 7% less, mostly inside the spread. All rows and commands: RESULTS.md, "plan item D"; raw lines in `data/2026-12-22-restack/`.
- Where it comes from (20,000 bodies, 24 threads): copying the bodies out 1.3 to 1.6 ms before, 0.1 to 0.2 after; the solver's set-up 1.4 to 2.0 before in the awake scenes, 0.3 to 0.5 after; freeing 0.1 to 1.0 before, 0.0 to 0.3 after.
- **Kept between ticks** (computed): about 32 MB at 20,000 equal bodies and 60 MB in `mixed`. Given back after 600 ticks in a row that need less than a quarter of the room for bodies.
- The groups of the impact estimate no longer share one kept buffer: #93 solves them on all threads.
- **Rule for whoever adds a buffer:** write every entry before reading it, and add it to `scribble` in the tests. `unset` hands out whatever was there.
- **For item 3 (A, S):** your `place` replaces `slot_of_row` (drop that buffer). `archetypes` also holds the copies' entries; only the first `own_archetypes` are written back. The vectors of `Relations` are still new every tick.

- **For item 3 (A, S), when the branches meet:** your `place` replaces `slot_of_row` (drop that buffer). Your sorted copy of the bodies wants a second `Vec<Body>` in `TickMemory`, swapped with `bodies`. `archetypes` now also holds the copies' entries; only the first `own_archetypes` are written back. The vectors of `Relations` are still new every tick.
- **For item 2 (C):** if the solver skips bodies, the skipped entries of `after` and `presses` hold an earlier tick's values, not zeros. Write them once or do not read them.
- **For item B:** `presses_before` is still cleared every tick, on all threads. A first pass that does not read it would save that.
- **PR #93 (impact records)** rewrites `impact.rs`: expect conflicts in `seed`, `solve_group` and `project`, where only the vectors' origin changed.

### 2026-12-21, item 3 (A and S, pair search and cell order), Karen job 9926: what I touch

- New `order_free/cell_order.rs`: `sort_by_cell(&mut bodies, owned) -> place` puts `bodies[..owned]` and `bodies[owned..]` each in the order of a Morton curve and returns the new index of every body (`place[old] = new`). `gather.rs` is **not** changed.
- New `order_free/pair_grid.rs`: the grid that proposes pairs. `Relations::find` keeps its signature and its set of pairs.
- `tick.rs`, small: one call after `bodies.len() > u32::MAX` is checked and before `LinkGroups::build` (links hold body indices, so the order must be fixed before them), and `write_back` gets `&place[first..first + rows]` instead of a fresh `slot_of_row`. `profile.rs` the same, with its own step `order_ms`.
- For item 4 (D): `sort_by_cell` allocates the sorted copy of the bodies (104 bytes each), two arrays of 16 bytes per body and `place`. At 20,000 bodies the sort takes 0.33 ms and the copy 0.59 ms, on 1 and on 24 threads alike, so the copy is probably mostly fresh pages: keep a second `Vec<Body>` and swap.
- For item 2 (C): body indices after the call are in cell order, not storage order. An active set can be a plain ascending list of indices and stays near in memory. `Relations::find` takes any slice of bodies.

### 2026-12-22, item 3 (A and S), Karen job 9926: results

Commit `901b4c5` against `fc34c77`, Kevin. All sizes, the commands and what "after" is at each size: RESULTS.md, "item 3"; raw lines in `data/2026-12-21-pair-search/`.

- **Tick time**, median `quiet_ms`: at 20,000 bodies 9 to 40% less on 1 thread, 1 to 23% less on 24; at 100,000, 12 to 41% less on 1 thread, 9 to 25% less on 24.
- **Hash:** unchanged in every case, before and after, on 1 and 24 threads, and on arm64 against the recorded hashes. The set of pairs is the same as before and the order of the bodies cannot reach a result, so no recording changed.
- Where it comes from (steps table in RESULTS.md): the search takes 40 to 84% less time at 20,000 bodies on 1 thread. The order costs about 0.9 ms there and pays in the passes only when the bodies no longer fit the caches: `solve` takes 15 to 30% less at 100,000 on 1 thread in the scenes with many contacts, 3 to 10% less at 20,000.

**When item 2 (C) and this one are both merged: sort the part, not the world.** With C a sleeping pile of 20,000 ticks in about 2 ms, and this order costs 0.8 to 0.9 ms if every body is sorted. Move the `sort_by_cell` call to the bodies C selects (`solve_part`), and pass the new places to `LinkGroups::renumber`, which C adds. My gain in `pile_asleep` and C's are the same time saved twice: do not add them up.

**For item 4 (D):** git reports conflicts with your branch in `mod.rs`, `profile.rs` and `tick.rs`. Fresh memory is most likely what is left of the order step: keep the sorted `Vec<Body>`, the two arrays of 16 bytes per body and `place`; then the arrays of the grid and of `Relations`.

**For item 1 (B, G):** from 1,024 bodies on, neighbours in space are now near in the index too (Morton order, owned bodies first, then copies). Below that, bodies are in storage order. Building the lists of `Relations` from the pairs still runs on one thread.

**Learned:**
- Threads that fall asleep cost more than small steps save. At 500 bodies on 24 threads the order step took 0.06 to 0.10 ms against 0.01 on one thread, hence the 1,024 (`kevin-threshold-256.log`). With 512 bodies per search task the search ran on one thread there and `mixed` and `slide` ticked 4 to 6% slower in all; with 128 they are level (`kevin-task-512.log`). `with_min_len` does not help a step that has no such limit: look for a bare `par_iter`.
- One-thread steps over all bodies show at 100,000: the bounds of the order and filling the grid took about 6 ms until they ran on all threads.
- Two runs a side mislead on 24 threads: `mixed` at 20,000 read +11% with 2 and -6% with 8. Small sleeping worlds jump between two levels, up to 3 times apart. Take turns in one slot and use medians.
- `--ticks 30` runs 33 ticks (3 are skipped but hashed): the recorded hashes in RESULTS.md need `--ticks 30`.

**Dead end:** cells of half the size with more cells looked at: clearly slower. Cells of 9/8 of the usual body's box were slightly better than 10/8 in piles.
