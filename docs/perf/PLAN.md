# Physics performance: the plan

Ranked by how much of a tick each item can remove, from the measurements in [RESULTS.md](RESULTS.md) (Kevin, 21 Dec 2026, commit `a6abb7e`). How the numbers were made: [README.md](README.md). Who works on what: [NOTES.md](NOTES.md).

Every item says which measured share of the tick it attacks. That share is the most the item can save. "Expected" is a judgement of how much of the share goes, and is marked as an estimate. All items are meant to leave every result bit unchanged, so each can be checked by the `hash` column; the two that are not are at the end and need the owner.

## Where we are

Order-free solver, the one Steven's 41 ms came from. Bodies that fit a budget on Kevin, one thread / all 24:

| Scene | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|
| Rock slide (`slide`) | 1,900 / 9,000 | 550 / 460 | 190 / 150 |
| Falling mixed rocks (`mixed`, the 20,000 test) | 1,400 / 7,000 | 450 / 390 | 190 / 160 |
| Rolling logs (`logs`) | 3,900 / 4,200 | 1,000 / 600 | 260 / under 100 |
| Resting pile, solved in full (`pile_awake`) | 2,300 / 19,000 | 600 / 520 | 210 / 160 |
| Resting pile, 99.5% asleep (`pile_asleep`) | 12,000 / 39,000 | 3,400 / 9,000 | 1,600 / 1,600 |
| Lying about, 1 in 20 moving (`strewn`) | 23,000 / 59,000 | 7,100 / 12,000 | 2,000 / 1,400 |
| Scattered, all moving, no contacts (`sparse`) | 25,000 / 67,000 | 7,400 / 11,000 | 2,200 / 1,600 |

So today 1 ms holds about 200 bodies that touch each other, or about 2,000 that do not. Threads buy nothing under 4 ms: below about 2,000 bodies the tick is faster on one thread.

Where a tick goes (one thread, 20,000 bodies; all 24 threads in brackets):

| Step | Dense and awake (`mixed`, `slide`, `pile_awake`) | Mostly asleep or apart (`strewn`, `sparse`, `pile_asleep`) |
|---|---:|---:|
| Solver passes | 84 to 88% (43 to 59%) | 20 to 28% (7 to 8%) |
| Pair search | 6 to 13% (10 to 22%) | 45 to 68% (34 to 48%) |
| Impact estimate (unequal masses only) | 2 to 3% (10 to 22%) | 0 |
| Set-up of the solve (allocate, fill) | 1 to 2% (8 to 18%) | 5 to 9% (19 to 25%) |
| Copy bodies out, final state, write back, free | 1% (4 to 9%) | 5 to 12% (19 to 24%) |

Rollback itself is not the cost: keeping a tick is 0.03 ms and going back 0.5 to 0.9 ms at 20,000 bodies. A step that is 16 ticks late costs 17 ticks (measured 16.5 to 18.4). The only way to make rollback cheap is a cheap tick.

## The items, largest first

### B. The pass kernel: solve each pair once, with less arithmetic

- **Share attacked:** the passes, 84 to 88% of a dense awake tick on one thread (mixed 20,000: 14.1% first and last pass + 73.6% the eight between), 74% for logs. One pass costs 122 to 143 ns per pair for equal spheres and 180 to 306 ns for mixed masses (about 500 to 1,300 CPU cycles per pair per pass), and more at 100,000 bodies (230 to 360 ns).
- **Why it is that much** (read in `solver.rs::relax`, `pair_push.rs`): every pair is worked out twice per pass, once from each body. Each time it solves the swept contact twice (`places` and `momentum` both call `touch`: `first_touch`, a square root, a normalisation, a division), rebuilds both `Side`s (two divisions each), and `together` compares every wish of a body with every other.
- **What to build, in this order, one owner:**
  1. A pair table built once per tick with what no pass changes (reach, start offset, the capped mass weights, the first-pass guesses). Same arithmetic, same bits.
  2. One visit per pair per pass: compute the contact once and hand each body its share. Pushes are already summed as integers, so the sum per body does not depend on who adds first; per-thread sums merged by addition stay bit-identical.
  3. After that, the contact arithmetic for a body's neighbours side by side (SIMD) on integer lanes.
- **Expected:** step 2 alone removes up to half of the share (40% of the tick); steps 1 and 3 an estimated further 20 to 40% of what is left. Together an estimated 2 to 3 times faster dense ticks [estimate]. Memory order is a separate lever, measured in item S.
- **Risk to same bits:** medium for step 2 while the arithmetic is `f32` (the two sides must be exact mirrors; today that holds only because each side computes its own), low once the solvers are in fixed point: integers mirror exactly. Low for step 1. Step 3 is safe only on integers and only with operations both CPU families have (no 64-bit SIMD multiply before AVX-512: keep the pair arithmetic in 32-bit values with 64-bit products).
- **Size:** large (1 to 2 weeks). **Starts after** `karen/fixed-point-solvers` lands: that branch rewrites these three files.
- **Files:** `order_free/solver.rs`, `pair_push.rs`, `light_body.rs`.

### S. Solver rows in spatial order

- **Share attacked:** the time the passes and the pair search wait for memory. Rows are solver indices, and in a world where entities came and went, neighbours in space are anywhere in memory. One pass costs 122 ns per pair at 1,000 bodies, 143 at 20,000 and 230 at 100,000 (`pile_awake`, one thread): the arithmetic is the same, the rest is cache misses.
- **Measured, not estimated:** the same ticks with rows created cell by cell instead of shuffled (`--order spatial`, no solver change, the same result bits in all 24 cases): at 100,000 bodies 29 to 57% less time on one thread (`mixed` 2,626 to 1,136 ms) and 20 to 45% less on 24 threads for the awake scenes (`mixed` 262 to 144 ms); at 20,000 bodies 14 to 26% less on one thread for piles and `mixed` (`slide` +10%) and 4 to 9% less on 24 threads; at 5,000 nothing on 24 threads. Runs of different sessions differ by 3 to 16% on their own, so only the 100,000 result and the one-thread result at 20,000 are firm.
- **What to build:** the solver copies bodies out of the world every tick anyway; copy them in cell order (the order the pair search computes) and write results back through the same index. The world's rows stay as they are.
- **Expected:** what was measured, less the cost of the indexed copy (an estimated 1 to 2% of a tick).
- **Risk to same bits:** none. The solver is built not to depend on order, and the two orders gave the same hash.
- **Size:** small (1 to 2 days), as part of A (its sort gives the order). **Files:** `order_free/relations.rs`, `gather.rs`.

### C. Sleeping bodies cost nothing

- **Share attacked:** everything a tick does for bodies that will not move. `strewn` at 20,000 with 93% asleep costs 13.6 ms (6.5 ms on 24 threads): 50% pair search over all bodies, 35% the solve (set-up and ten passes that visit every sleeper), 7% copying them out. `pile_asleep` at 20,000 with 99.5% asleep still costs 30.9 ms, a fifth of the pile solved in full (171 ms), where the default solver takes 1.4 ms from the same state. A world that sleeps entirely costs about 200 ns per body, 75% of it in a solve that has nothing to do (1,000 bodies: 0.18 ms).
- **What to build:**
  1. A world entirely asleep returns before the solve is set up. A few lines.
  2. An active set: the bodies that are awake, plus every body within the number of contact steps the solver can reach in one tick (the same bound the border copies use: `copy_hops`), found by walking out from the awake ones. Only these are searched and solved; all others are written back as they are. The rule is not new: it is the one that makes two servers agree.
- **Expected:** step 1 removes about 75% of an all-asleep tick. Step 2 removes most of the 85% in scenes like `strewn`, where sleepers are apart from what moves: an estimated 3 to 5 times faster there [estimate]. In one deep pile with a few grains awake it helps less: 59 steps reach across most piles, so the pile is searched anyway (10 steps when all masses are equal).
- **Risk to same bits:** none for step 1. Medium for step 2: the bound must be the solver's real reach (it is proven by `the_last_copy_can_decide_which_strike_claims_a_contact`); a body left out wrongly changes results silently, so the check is the hash on every scene plus a test that compares with the full solve on random scenes.
- **Size:** step 1 hours, step 2 medium (3 to 5 days). Can start now.
- **Files:** `order_free/tick.rs`, a new `order_free/active.rs`, `wake.rs`.
- **Built (22 Dec 2026, `karen/perf-sleeping-bodies`):** both steps. The set is narrower than planned: two neighbour steps from what moves, not `copy_hops`, because an unstruck sleeper ignores still neighbours; the estimate, the impact records of #93 and the support wave get their full reach only in ticks where they can run, and a check after the solve catches the rest. On the whole-number solver, at 20,000 bodies, `pile_asleep` went from 29.7 to 3.1 ms on one thread (9.6 to 3.3 on 24), `strewn` from 15.2 to 4.0 (8.0 to 4.3); a deep pile with a few grains awake gains as much as `strewn`. Same hashes. What is left is set-up on one thread: see NOTES.md.

### A. Pair search

- **Share attacked:** 6 to 13% of a dense awake tick on one thread, 10 to 22% on 24 threads (it scales worse than the passes); 45 to 68% when most bodies sleep or are apart. It costs 800 to 1,000 ns per body at 5,000 to 20,000 bodies in piles and 1,250 to 1,330 ns at 100,000 (190 to 320 ns when bodies are apart), every tick, moving or not.
- **Why** (`relations.rs::close_pairs`): every body is entered in every grid cell its box overlaps (cells are twice the average body, so usually 8 or more), the 16-byte entries are sorted by comparison, and the pair lists are then built by one thread.
- **What to build:** a counting sort into cells (two passes over the bodies, no comparison sort), each body in one cell of a grid sized for it (two levels: usual bodies and big ones), neighbours looked up in the adjacent cells; vectors kept from tick to tick. The pair test (`paths_come_close`) stays as it is, so the set of pairs stays the same, and the solver does not care about their order.
- **Expected:** 3 to 5 times faster search [estimate: region-grid code of the default solver does the same job inside a tick that is 2.5 times cheaper overall]. That is 4 to 10% of a dense tick on one thread, 7 to 17% on 24, and 30 to 50% of a sleepy or sparse one.
- **Risk to same bits:** low. The pair set is defined by geometry, not by the grid; `relations_may_be_solved_in_any_order` covers the order.
- **Size:** medium (3 to 5 days). Can start now (the fixed-point branch changes 14 lines here: branch from it).
- **Files:** `order_free/relations.rs`.

### D. Tick memory: no fresh vectors every tick

- **Share attacked:** copy out, set-up, final state, write back and free: 2 to 3% of a dense tick on one thread but 16 to 23% on 24 threads, because they run on one thread or fault in fresh pages while the passes scale; 10 to 21% of a sparse or sleepy tick on one thread and 38 to 49% on 24. A tick allocates 13 to 17 MB at 20,000 equal bodies and 41 to 44 MB with mixed masses (most of it two zero-filled `Press` arrays of 64 bytes per contact side), and frees it all at the end. `Body` is 104 bytes, `PassState` 136, and every pass writes a whole `PassState` per body.
- **What to build:** the vectors live in the resolver and are reused (as the default solver's region buffers already are); bodies are copied out on all threads; `Press` entries only for contacts between unequal masses; the pass state split into what neighbours read (three offsets and flags) and the rest.
- **Expected:** most of the share [estimate]: 2% of a dense tick on one thread, 10 to 20% on 24 threads and of sparse ticks.
- **Risk to same bits:** none (scratch memory only).
- **Size:** small to medium (2 to 4 days). Can start now; the two lines in `solver.rs` that allocate go in with B.
- **Files:** `order_free/gather.rs`, `body.rs`, `tick.rs` (after C), `grain_writeback.rs`, `region_resolver.rs` (`run_order_free`).

### H. Impact estimate on all threads

- **Share attacked:** 2 to 4% of a tick with unequal masses on one thread, but 10% (`slide`) to 22% (`mixed`) on 24 threads: it runs on one thread. PR #93 adds its records to this step and reports 41.3 to 53.6 ms for the 20,000 test, so the share grows.
- **What to build:** which strike claims which body stays in key order on one thread; the solves of the groups, which do not share bodies, run side by side.
- **Expected:** most of the share on many cores, nothing on one [estimate].
- **Risk to same bits:** medium (the claims are order-sensitive by design; only the solves may be spread).
- **Size:** medium. **Starts after** PR #93 lands: it rewrites `impact.rs` (612 lines).
- **Files:** `order_free/impact.rs`.

### E. Links

- **Share attacked:** in `logs`, building the link groups is 7.6% of the tick on one thread and 13% on 24; the tick makes 44 allocations per body (887,536 per tick at 20,000 bodies, 90 MB), and a sample on the Mac put 14% of the time in the allocator and 11% in the link code. The scene gains only 1.3 times from 24 threads (94.9 to 73.1 ms).
- **What to build:** keep the groups and their matrices while the set of links is unchanged; scratch vectors per worker instead of per call.
- **Expected:** an estimated 15 to 25% of a tick with many links [estimate], more on many cores.
- **Risk to same bits:** low (rows stay in key order).
- **Size:** small to medium. Starts after the fixed-point branch lands (it rewrites 260 lines of these two files).
- **Files:** `order_free/link_groups.rs`, `link_solve.rs`.

### G. Small worlds on one thread

- **Share attacked:** below about 2,000 bodies all threads are slower than one: `mixed` 100 bodies 0.21 ms on one thread, 0.42 ms on 24; 500 bodies 4.8 against 5.8 ms. Worst ticks are far worse (`mixed` 2,000: 9.2 ms median, 71 ms worst on 24 threads).
- **What to build:** below a body count, run the tick on the calling thread; above it, size the tasks by the work (`TASK` is fixed at 512 bodies, so 1,000 bodies make two tasks).
- **Expected:** up to 2 times at 100 to 500 bodies, and steadier ticks [measured: the one-thread column].
- **Risk to same bits:** none (already the same on any thread count).
- **Size:** small. With B (same file).

### F. Going back in place

- **Share attacked:** going back costs 0.5 to 0.9 ms at 20,000 bodies whatever the depth, against 37 to 300 ms for the tick. It matters only when ticks are near 1 ms.
- **What to build:** what `docs/rollback.md` lists: write the kept columns back in place when no entity came or went.
- **Expected:** most of that 0.5 to 0.9 ms [estimate]. Last, until the tick is small.
- **Risk to same bits:** low. **Size:** small. **Files:** `scheduler/history.rs`, `scheduler/simulation.rs`.

## Needs the owner: these change results

- **Fewer passes.** One middle pass is 8.5 to 9.2% of a dense tick on one thread. Going from 10 to 6 saves about a third and shortens the border copies, but piles press deeper into each other ([order-free-solver.md](../order-free-solver.md) has the overlap tables). A quality decision, not a speed-up.
- **Warm starting** (start each tick from last tick's pushes, then fewer passes). Needs a stored value per contact that is rolled back and agreed between servers: new replicated state, the highest risk to same bits on this list. The impact records of PR #93 are a first stored value per body (a grain grows from 20 to 56 bytes). Not before B and C show what is left.

## Who can work at the same time

| Wave | Items | Condition |
|---|---|---|
| 1, now | C (tick.rs, active.rs, wake.rs), A with S (relations.rs, the copy-out order in gather.rs), D (the rest of gather.rs, body.rs, writeback), F (scheduler) | Branch from the head of `karen/fixed-point-solvers` |
| 2 | B with G (solver.rs, pair_push.rs, light_body.rs), E (link files) | After the fixed-point branch is merged |
| 3 | H (impact.rs) | After PR #93 is merged |

No two items of a wave share a file, except `tick.rs` (C then D) and `gather.rs` (A's owner changes the order bodies are copied in, D's owner where they are copied to: agree in NOTES.md first). Each agent keeps to its files, appends to [NOTES.md](NOTES.md) and proves "same bits" with the `hash` column before and after.

## What this adds up to

On 24 threads the 20,000-body test is 36.9 ms. If B halves the passes, A makes the search 4 times faster, and D and H remove the one-thread steps, it lands near 11 to 16 ms [estimate from the measured shares: passes 43%, search 10%, estimate 22%, set-up and copies 20%]. On one thread the same test goes from 297 ms to about 110 to 150 ms [estimate: passes 88%, search 6%]. One millisecond at 20,000 touching bodies is 37 times away and is not on this list. What the list can reach in 1 ms on one thread is an estimated 400 to 600 touching bodies (from 200) and, with C, several thousand bodies of which a few hundred move (from 2,000).

## What has to be measured again

After the fixed-point branch: everything (every pair's arithmetic changes). After PR #93: `mixed`, `slide`, `logs` and `rollback` (the estimate grows, a stored grain grows from 20 to 56 bytes). Details: [README.md](README.md).
