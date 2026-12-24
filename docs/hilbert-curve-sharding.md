# Hilbert Curve Sharding (an idea to try)

> **Status: an idea to try. Not decided, not implemented.**
> The current server-authority design is in `.github/instructions/networking.instructions.md` (fixed ~192 m cells, consistent hash ring). That design still applies. This page records an alternative Steven wants to try, so it is not lost. Do not build it until it has been benchmarked and agreed. Use 2 has been [measured](#measured-ranges-against-a-hash-ring); Use 1 has not.

## Source

Steven described this idea in his Latch Engine Reddit series (account u/Unbroken-Fun). It was never written into the repo before.

- Post 4, "Latch Engine Post 4: Benchmarks", r/gameenginedevs, 2025-12-13: https://www.reddit.com/r/gameenginedevs/comments/1plxuzw/latch_engine_post_4_benchmarks/
- His reply in that thread, 2025-12-15 (comment `nu45v4f`): https://www.reddit.com/r/gameenginedevs/comments/1plxuzw/latch_engine_post_4_benchmarks/nu45v4f/
- Related: his reply under Post 2, 2025-11-20 (comment `npumex3`): https://www.reddit.com/r/gameenginedevs/comments/1p1eeyt/latch_engine_post_2/npumex3/
- Related: his reply under Post 3, 2025-11-29 (comment `nrdmw1j`): https://www.reddit.com/r/gameenginedevs/comments/1p3y4cg/latch_engine_post_3/nrdmw1j/

## The idea in Steven's words

From Post 4 (2025-12-13):

> A huge degree of ECS performance depends on CPUs prefetching the right component data. Measuring the success rate of this prefetch will help me judge the value of some of my crazier ideas like using Hilbert Curves to segment space.

A reader asked for more. His full reply (2025-12-15, verbatim):

> I had two use cases in mind:
>
> **Use 1: SHG Indexing**
>
> In physics, Spatial Hash Grids (SHGs) reduce checks from O(n\^2) to O(n) by only testing entities in the same or neighbor cells.
>
> The concern is how this works in RAM. Suppose a 2D world is split into a 100x100 grid (10k cells). RAM is linear, so a 2D coordinate must map to a 1D index, commonly:
>
>     index = row * 100 + col
>
> For cell (20, 30), the index is 2030. Its neighbors are:
>
> * Vertical: +/- 100
> * Horizontal: +/- 1
> * Diagonal: +/- 99-101
>
> When a CPU reads memory, it fetches a cache line (typically 64 bytes) assuming that nearby memory will be needed soon. This works for horizontal neighbors, but not for vertical or diagonal neighbors. Reading all neighbors usually requires 3 trips to RAM!
>
> Question: can we map (x,y) to RAM so nearby cells are nearby in memory?
>
> That's what a **Hilbert Curve** does! Points close in 2D tend to stay close in 1D.
>
> However, it's unclear if this will help:
>
> * Perfect locality is impossible, so worst cases may outweigh average gains
> * Computing a Hilbert index is much more expensive than `row * N + col`
>
> **Use 2: Server Load Balancing**
>
> One "hard" part of game making is server authority for large shared worlds (e.g. MMOs).
>
> One approach is splitting the world into sectors and assigning each to a server. But if players cluster in one area then one server is overloaded while others are idle!
>
> I want to rebalance load dynamically. But how do you adjust arbitrary boundaries in an arbitrary grid?
>
> The problem is simple if the world is a 1D list of cells. Then you can assign contiguous index ranges to servers such that each server gets roughly (total entities / server count).
>
> Interacting entities (collisions, AoE, LOS, etc.) are usually spatially close, and it's ideal if they're handled by the same server. A **Hilbert Curve** gives us that: nearby entities are likely to be on the same server!
>
> Load balancing happens by shifting ranges at the boundaries. For example:
>
> * Server A: cells 0 - 3k
> * Server B: cells 3k - 6k
> * Server C: cells 6k - 10k
>
> If A is overloaded, it sheds cells near 3k to B, but not arbitrary internal cells (that would fragment ownership). It also can't shed directly to C - only adjacent servers can swap load.
>
> This restriction is only for load shedding. Normal ownership transfer still happens freely when entities move, since authority is based on location.

Related context from his Post 2 reply (2025-11-20):

> My engine will allow you to add or remove servers to a cluster at runtime, similar to how you can add or remove pods to a Kubernetes cluster while it's still active. When new pods are detected, work starts being offloaded onto them. When a pod leaves the cluster, its work is snatched up by remaining pods.

> It also means we can compute the current tick by subtracting the simulation start time and doing a bit shift -- which makes it possible for a server to know if it's getting "behind" in the simulation so it can panic and shed load to nearby servers.

And from his Post 3 reply (2025-11-29), on Use 1:

> One thing I wanted to benchmark that's *somewhat similar* (at least in the "perform math to compute the index" sense) was using a Hillbert Curve for the grid, as this should be more likely to have very high spatial locality, meaning fewer cache line fetches. I intend to measure multiple options and see what performs best.

## Why he thinks it helps

- **Load follows players.** Servers own ranges sized by entity count, not by area. When players crowd one region, more servers share that region.
- **Interactions stay on one server.** A Hilbert curve keeps most spatial neighbours close on the 1D list. Collisions, area effects and line-of-sight checks between nearby entities then mostly happen inside one server.
- **Rebalancing is simple.** Moving a boundary on a 1D list is easy. Moving boundaries in a 2D grid is not. Shedding only boundary cells, and only to the adjacent server, keeps each server's area in one piece.
- **Use 1 (memory layout):** Hilbert-ordered grid cells would put vertical and diagonal neighbours closer in RAM. That could mean fewer cache-line fetches per neighbour scan. He was not sure this beats the cost of computing the index, and wanted to measure it.

## How it relates to the current networking doc

The current design (`.github/instructions/networking.instructions.md`, `docs/architecture.md`):

- **Cells:** "Fixed spatial regions (~192 m grid, tunable)". "One cell = one authoritative server instance". MMO scaling: "Cell size: 128-256 m with 2-cell hysteresis".
- **Scheduling:** "Consistent hash ring". "Workers auto-balance load via consistent hashing".
- **Hand-off:** "snapshot → transfer → resume (no dual authority)".
- **Membership:** gossip (SWIM-style), embedded Raft leader, "Automatic reassignment on failure".

Differences:

| | Current doc | Hilbert idea |
|---|---|---|
| Unit of authority | One fixed ~192 m cell per server instance | A contiguous range of (smaller) cells along a Hilbert curve |
| How cells map to servers | Consistent hash ring: cells land on pseudo-random points, so neighbouring cells usually go to different servers | Contiguous ranges: neighbouring cells usually go to the same server |
| What is balanced | Number of cells (the ring spreads keys evenly) | Number of entities (roughly total entities / server count) |
| Reaction to crowds | None described beyond reassignment on failure | Overloaded server sheds boundary cells to the adjacent server |
| Server joins/leaves | Ring moves few keys | Ranges would be split or merged (not yet described) |

What could stay as it is: fixed tick, rollback, the snapshot → transfer → resume hand-off, gossip membership, Raft leader, combat bubbles. The idea changes how cells are assigned to servers. It does not change how one transfer works.

## Measured: ranges against a hash ring

`cargo run --release -p latch_net --example partition_bench -- run` ([#27](https://github.com/UnbrokenTechnology/latchengine/issues/27)). A world of 3 x 3 km; four fifths of its bodies walk to one place (10 to 12.5 m/s), stand there one to the square meter for 48 s, and go home. Hand-overs and copies are counted, not estimated: `check` runs the same crowd through the real `BorderExchange`; every tick compared agrees.

**Models, not engine code:** the ring (128 points per server), the ring that sheds (a server above 125% of the mean passes cells to the next one with room), the two Hilbert rules, and the crowd, whose bodies do not collide. Neighbors: two adjacent servers compare loads, as described above. Totals: each border also knows the load of the whole curve; cells still move between adjacent servers only. At most 5% of the mean load, or one cell, crosses a border per tick.

The margin is 12.2 m (bodies of 0.8 m and equal mass). All numbers are medians of three seeds. "Stay" is while the crowd stands. Heaviest is the server with the most to do, against the mean number of bodies a server owns: by the bodies it owns, and with the copies it holds. Late start: nothing moves while the crowd gathers, then ticks until the heaviest server owns at most 1.25 times the mean.

### A huge crowd: one million bodies, crowd 1 km wide

| Servers | Cells | Rule | Copies per tick, whole run | Copies per tick, stay | Heaviest, owned | Heaviest, with copies | Late start: ticks |
|---|---|---|---|---|---|---|---|
| 16 | 192 m | ring | 244,000 | 243,000 | 2.19 | 2.57 | never |
| | | ring that sheds | 249,000 | 259,000 | 1.24 | 1.57 | 3 |
| | | Hilbert, neighbors | 104,000 | 155,000 | 1.57 | 1.78 | never |
| | | Hilbert, totals | 103,000 | 169,000 | 1.35 | 1.60 | never |
| 16 | 48 m | ring | 1,148,000 | 1,153,000 | 1.28 | 2.70 | never |
| | | ring that sheds | 1,148,000 | 1,152,000 | 1.23 | 2.62 | 0 |
| | | Hilbert, neighbors | 120,000 | 204,000 | 1.08 | 1.33 | 195 |
| | | Hilbert, totals | 119,000 | 211,000 | 1.03 | 1.31 | 102 |
| 64 | 48 m | ring | 1,237,000 | 1,247,000 | 1.88 | 4.13 | never |
| | | ring that sheds | 1,240,000 | 1,251,000 | 1.24 | 2.82 | 221 |
| | | Hilbert, neighbors | 248,000 | 393,000 | 1.62 | 2.40 | never |
| | | Hilbert, totals | 249,000 | 414,000 | 1.12 | 1.73 | 142 |

### A crowd of players: 8,000 of 10,000 bodies in a circle 100 m wide, 16 servers

| Cells | Rule | Copies per tick, stay | Heaviest, owned | Heaviest, with copies |
|---|---|---|---|---|
| 192 m | ring that sheds | 2,600 | 9.18 | 10.87 |
| | Hilbert, totals | 2,200 | 9.18 | 10.87 |
| 48 m | ring that sheds | 12,100 | 3.58 | 6.91 |
| | Hilbert, totals | 9,100 | 3.58 | 6.85 |
| 24 m | ring that sheds | 28,500 | 1.22 | 5.42 |
| | Hilbert, totals | 17,800 | 1.81 | 4.47 |

### What this shows

- With cells of the same size the ranges copied less than the ring that sheds in every run: 10,000 and 100,000 bodies on 4, 16 and 64 servers with cells of 192, 48 and 24 m, and a million on 16 and 64 servers with 192 and 48 m. Against the plain ring a few smaller runs went the other way while the crowd stood.
- Small cells balance a huge crowd better. They cost the ring almost five times the copies and the ranges about a fifth more.
- A cell cannot be split. Where one cell of the crowd holds more than a server's share, no rule balances it.
- A tight crowd is the hard case. Smaller cells spread who owns it, but most of it is then within the margin of several servers, so its copies become most of the work. How much a copy costs against an owned body is not measured.
- With 192 m cells on 16 servers the ring that sheds balances a huge crowd best: it can hand a cell to any server, a range only to its neighbor.
- Neighbors alone (question 7) leave a slope of loads across 64 servers. A limit of 20% per tick instead of 5% did not help; totals mend it.
- Totals that follow a huge crowd all the time, with 48 m cells, have nothing to catch up.
- Cells do go back and forth where they are too big to balance: with the Hilbert rules, at worst 29% of cell moves were undone within a second. At a million bodies and 48 m cells it was under 6%.

Not measured: time per tick, network delay, bodies that collide, servers that join or leave.

## Open questions

1. Does it replace the consistent hash ring, or only the cell-to-server assignment (with the ring kept for bubbles, services or other work)?
2. Cell size along the curve: keep ~192 m cells, or use much smaller cells so boundaries can move in small steps?
3. 2D or 3D curve? Most large worlds shard on the ground plane. What curve order fits the i32 world (about 43 km per axis at the default scale)?
4. Load measure: entity count (his text), players, or measured CPU time per cell?
5. Who decides a boundary move, and when? The Raft leader, or the two neighbours? How is the move made deterministic and tick-aligned so that rollback and replay still work?
6. Hysteresis and rate limits, so boundaries do not swing back and forth.
7. Only adjacent servers can swap load. If server A is overloaded and C is idle, load must pass through B. How fast can that cascade be?
8. Where does a newly joined server go on the curve, and how are a leaving server's cells split between its two neighbours?
9. Hilbert locality is not perfect. Where the curve folds, neighbouring cells can be on different servers. How do cross-server interactions work there (combat bubbles, the existing border handling)?
10. Does replay stay identical with a different number of servers? He wants that (Post 2 reply).
11. Use 1 needs measurement first. That needs a cache-miss benchmark, such as the xctrace-based harness from Post 4, which is not in this repo.
