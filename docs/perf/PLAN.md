# Physics performance: what is left to gain

Ideas for a faster order-free tick, largest first. None of them changes a result, so the `hash` column of `physics_bench` checks each one ([README.md](README.md)).

## Where the time goes

Order-free solver, 3,000 bodies, ms per tick (middle of three runs on a 24-thread Windows x86-64 machine that was busy with other work, so only a rough guide):

| Scene | 1 thread | 24 threads |
|---|---:|---:|
| Resting pile, sleeping off (`pile_awake`) | 15.2 | 4.9 |
| Falling rocks of mixed masses (`mixed`) | 29.2 | 9.7 |
| Rock slide (`slide`) | 22.1 | 7.7 |
| Rolling logs made of linked spheres (`logs`) | 7.1 | 5.1 |
| Scattered, all moving, almost no contacts (`sparse`) | 1.0 | 1.2 |
| Lying about, 1 in 20 moving (`strewn`) | 0.3 | 0.5 |
| Pile, all asleep (`pile_asleep`) | 0.1 | 0.1 |

- **Bodies that touch:** the solver's passes are most of the tick.
- **Bodies apart:** the solve is the largest part though almost nothing touches, then the pair search.
- **Rollback:** keeping and going back are cheap. A step that is 16 ticks late costs 17 ticks, so only a cheap tick makes rollback cheap.

## Ideas

| Idea | Why |
|---|---|
| Sleeping bodies cost less still | They are not searched or solved, but every tick still reads, copies and writes back all of them |
| Less fresh memory every tick | The solve, the links and the list of bodies keep theirs (`order_free/memory.rs`). The pair search, the active set, the sort by place and the impact estimate still allocate anew. `tests/tick_allocations.rs` counts them: its limits may only go down |
| Impact estimate on all threads | It runs on one thread. Which strike claims a body must stay in key order; the solves can run side by side |
| Links | Which links hang together is worked out anew every tick, also when no link changed |
| Fewer tries in the light bodies' search | Where masses differ, `light_body::balance` is a large part of a pass |
| Several pairs side by side (SIMD) | The contact of a pair reads one compact row (`pair_pass`), which is the layout this needs |

**These change results and need a decision:** fewer passes (piles press deeper into each other), and starting each tick from the pushes of the last one (more stored state, which rollback and servers must agree on).

## Rules

- **The same bits everywhere.** No fused multiply-add, no fast-math, no estimates of roots, no float sum whose order depends on threads.
- **Measure all scenes,** also when the change is for one.

## Tried without gain

- One 144-byte record per pair, written whole in every pass: faster on one thread, slower on 24, where memory is the limit. The flags lie apart for that reason.
- Keeping small worlds on one thread by counting pairs and bodies.
