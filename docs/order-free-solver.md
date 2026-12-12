# Order-free solver

Code: `crates/latch_core/src/collision/order_free/`. Tests: `crates/latch_core/tests/order_free_*.rs`. Demo videos: `cargo run --release -p latch_core --example order_free_two_server -- OUT.mp4` and the same with `sizes_masses_chain` (need `ffmpeg` with libass).

Switch it on with `ResolverConfig { order_free: true, .. }`. It is off by default, and then the resolver gives the same bits as before. Every grain needs a `scheduler::Key`.

Spheres may have their own size and mass, and may be linked (see below). The default solver knows only equal spheres without links; with the switch off, a world that has such components is an error (`BodiesNeedOrderFree`), not a wrong result.

## What it is for

Two bodies touching is a relation. Solving it is plain arithmetic on the two bodies, so any server that cares about the result can do it, and no server has to own it, **provided every server gets the same bits**. The default solver cannot promise that: it updates grains one after another, so the answer depends on the visiting order, on storage rows and on where regions are cut.

## How it works

Each tick makes a fixed number of passes (`iterations`, 10 by default). A pass computes every body's new state from the state the previous pass left, never from a state already updated in the same pass.

| Rule | Why |
|---|---|
| A pass reads only the previous pass | No visiting order exists that could matter, and a push travels exactly one neighbour per pass |
| Both sides compute a relation the same way and get opposite pushes | Any server may solve it |
| Pushes are added as integers (1/256 unit) | Integer sums do not depend on order, float sums do |
| Ties go by `Key` | Storage rows differ between servers |
| Which bodies may touch is decided from the state at the start of the tick | Every server that has both bodies agrees |
| The "is it at rest" and "does it wake a sleeper" checks read the pass before the last | Otherwise influence would travel one neighbour farther than the passes |
| Waking climbs at most `iterations` bodies per tick | The default solver wakes a whole pile at once, which no fixed copy depth could cover |

A body pushed by several others at once would overshoot if each push acted alone, so each relation corrects only its part (mass splitting, Tonge et al. 2012). The number of pushes is taken from the passes before.

The arithmetic of one push is `f32` with only `+ - * /` and `sqrt`, which IEEE 754 defines exactly, and is rounded to fixed point before anything is added.

## Places and momentum

A pass solves two things side by side for every body: **where it ends** (nothing overlaps at the end of the tick) and **how fast it leaves** (momentum). They need different rules:

- A body's end stays within half the contact margin of its path, so that bodies not found as neighbours cannot touch. The momentum is not cut. (The first version of this solver cut both and lost momentum in fast hits: 3,000 units/tick became 1,169.)
- Momentum is shared by the true masses, so a hit keeps it. Places are shared as if no body were more than 2 times as heavy as the other. Pushes are never taken back within a tick, and with the true masses a light body between heavy ones rattles and does not fall asleep. 2 was better than 4 and 10.
- A body takes the whole correction of a resting contact with one below it only if that one is itself held up: it began the tick not falling, or was lifted by the previous pass. Otherwise a heavy ball would be carried by grains that are still falling. Without the first half of that rule a free-standing pyramid slumps.

## Sizes and masses

`SphereBody { diameter, mass }` is an optional component. Without it a sphere has `SphereParams::diameter` and mass 1. `SphereBody::IMMOVABLE` as mass: moves by its own velocity only, through walls, whatever it meets.

Velocities are stored in whole units per tick (10 µm), so a body's momentum is known to half a unit times its mass. That is the limit in the table below: 1:1,000 at 300 units/tick should give the heavy one 0.6, which is stored as 0 or 1.

## Links

`DistanceLink { a, b, length }` keeps two spheres' centres at `length`. It is an entity of its own with a `Key` and no position, has no state, and belongs to the owner of the sphere with the smaller key (`relation_owner`). Linked spheres do not collide with each other. A link to a sphere that is not there does nothing. A schedule must declare `looks_up` for `SphereBody` and `DistanceLink`.

Solved one by one, links would need as many passes as the chain has links, and a heavy ball at the end far more. So **all links that hang together are solved at once**, exactly, as one system of equations (a direct solver, rows ordered by key, hence the same bits everywhere). Its cost grows with the length for a chain, faster for nets. The free swing of a group uses the RATTLE scheme from molecular dynamics in up to 64 small steps per tick; it keeps length and energy. An immovable sphere does not join the groups hanging on it.

A group sleeps and wakes as a whole.

## Two servers

A server runs `RegionResolver::run_with_copies(world, copies)` (through `System::run_world_with_copies`): its own bodies plus copies of the neighbour's, as of the start of the tick. It solves all of them and keeps only its own. Results are never sent.

**With `iterations` passes, the copies must reach `iterations` neighbours past the border.** The outermost copy lacks a neighbour, so it is wrong after the first pass. The error moves in one body per pass, and after the last pass it is one body short of the border.

As a length, for any scene, from the centre of any of the server's own spheres:

> **copy distance = `iterations` × (largest diameter + contact margin + 2 × longest step of any body in one tick)**

That is `RegionResolver::copy_distance(largest, max_step)`. One big or fast body anywhere sets it for all. It is a worst case; what a scene needs is the distance to the tenth neighbour.

**A linked group counts as one body, however long it is.** If any sphere of it is within the distance, copy all of its spheres and links, and then everything within the rest of the distance of *any* of them. A pull passes through a whole chain within a pass, so no number of links short of all is enough.

| Scene, 10 passes | Copied | First tick that differs |
|---|---|---|
| Queue of touching spheres 1.6 to 9 m wide, each twice as heavy as the next | up to the centre of the tenth (42.4 m) | never (3,000 ticks) |
| same | 10 µm less | 0 |
| Mixed pile of 1,200 (masses 1 to 1,280) | by the rule (110,000 units) | never (600 ticks) |
| same | 8,000 units | differs |
| Chain of 30 links, ball 100, swinging across the border | all 31 spheres | never (1,500 ticks) |
| same | 29 / 20 / 10 of 31 | 280 / 167 / 56 |
| Chain pulled over 900 grains | group rule, 30,000 units | never (450 ticks) |
| same | 30,000 units, its spheres one by one | differs |

40 cars in a queue, 20 per server, pushed by the last one, 10 passes:

| Cars copied | First tick that differs from one server |
|---|---|
| 0 to 3 | 28 (the push arrives) |
| 4 to 6 | 29 |
| 7, 8 | 35 |
| 9 | 93 |
| 10, 11, 12 | never (10,000 ticks) |

Shallow copies can look right for a while, because a push that has passed through nine cars is often smaller than one unit (10 µm) and is rounded away.

The rule's distance is generous for piles: a sand heap that needs 20 diameters by it agreed from 10 on.

## What it costs

Numbers come from `order_free_quality.rs` and `order_free_mixed_quality.rs` (ignored tests). M1 Max, other jobs running (load about 10), so times are rough. Overlap is in percent of the smaller sphere.

Equal spheres, which the default solver can run too:

| | Default, 10 passes | Order-free, 10 | Order-free, 20 |
|---|---|---|---|
| Pyramid of 10 layers, free-standing, 2,000 ticks | stands | stands | stands |
| Silo of 50 / 200 layers, worst overlap (worst of 3 piles) | 18 / 24% | 14 / 22% | |
| Same, average overlap at rest | 0.13 / 0.25% | 0.5 / 0.6% | |
| Queue pushed at 20 m/s, worst overlap | 41% | 12% | 5% |
| Momentum of a queue 5 / 100 ticks after a hit | 103 / 12% | 100 / 100% | 100 / 100% |
| Two spheres hit at 300 / 3,000 / 20,000 units/tick: momentum left | 118 / 38 / 6% | 100 / 100 / 100% | |
| 100,000 grains awake, ms per tick | 62 | 140 | 253 |

Before sizes, masses and links the order-free time was about 90 ms: places and momentum are now two solves per contact.

Sizes and masses, order-free only:

| Momentum left after a hit, striker : struck | 300 units/tick | 3,000 | 20,000 |
|---|---|---|---|
| 1:10 / 10:1 | 102 / 100% | 100 / 100% | 100 / 100% |
| 1:100 / 100:1 | 108 / 100% | 101 / 100% | 100 / 100% |
| 1:1,000 / 1,000:1 | 7 / 100% | 111 / 100% | 101 / 100% |

What is missing or too much is the rounding of the heavy body's velocity (at most half a unit).

A ball of 100 or 1,000 grain masses, set on or dropped 10 diameters onto 1,152 grains: worst overlap 6 to 10%, 3 to 5% at rest, does not sink, sleeps.

2,880 mixed spheres (three piles), falling into a box:

| Passes | Worst overlap, for a moment | Ticks with a pair over 25%, of 1,500 | At the end, worst | average |
|---|---|---|---|---|
| 10 | 61 to 80% | 92 to 201 | 4 to 19% | 0.5 to 0.6% |
| 20 | 40 to 62% | 9 to 17 | 3 to 5% | 0.3% |
| 40 | 28 to 47% | 2 to 8 | 2 to 5% | 0.1% |

**Use 20 passes for piles with large mass ratios** (and copy for 20).

Chains of 10, 50 and 200 links, with an end ball of mass 1 or 100:

| | Worst stretch | Energy after 1,000 / 5,000 ticks | ms per tick, 10 / 50 / 200 links |
|---|---|---|---|
| Hanging | 0.000% | | 0.2 / 0.4 / 1.0 |
| Released 30° from the vertical | 0.07% (0.5% once, 200 links hitting themselves) | 97 to 101% / 93 to 103% | 0.3 / 0.5 / 1.2 |
| Released from the horizontal: whips and hits itself | 0.1 to 23%, over 1% in at most 103 of 5,000 ticks, 0.06% at the end | 45 to 70% / 18 to 55% | 0.3 / 0.6 / 1.8 |

More passes mean deeper copies: 20 passes need 20 neighbours.

Momentum is kept because a body's velocity is its displacement without the moving out of overlaps. The default solver takes the smaller of two motions, which loses speed in every chain of contacts.

## Not done yet

- **A light body between heavy ones** is pressed in deeply for a few ticks in a fast hit, because a pass passes on little of the heavy one's push. It does not come out on the other side, and the total momentum is right, but the second heavy body gets its part too slowly (1,000 : 1 : 1,000 at 300 units/tick: 248 and 52 after 600 ticks instead of 150 and 150). A direct relation between the two heavy ones would fix it.
- **A chain that whips loses energy**: links that turn faster than 64 steps per tick can follow are held together at the expense of energy.
- **Copies are chosen by the caller.** Nothing in `latch_net` sends them yet; the tests and the demos exchange them inside one process. Copying whole groups limits how much one chain may hold together: a net across a whole world would be copied to every server.
- **One architecture tested.** The arithmetic should give the same bits on any IEEE 754 machine, but no test compares two kinds of CPU.
- **Not combined with locked sleeping.** A locked block moves as one body however wide it is, so it needs one owner or a copy of the whole block.
- **Sleep**: one awake grain brings back the full neighbour search. Very deep piles (200 layers) still have a third awake after 1,500 ticks. A struck sleeping body moves in the same tick. A heavy body that drifts slower than `rest_speed` without gravity falls asleep and loses its momentum.
- **Falling piles are braked** by `linear_damping` as in the default solver.
- **Spheres only.** Capsules and boxes need orientation, angular velocity and inertia, several contact points per pair, and their own longest extent in the search box and in the copy distance (the rule itself stays). A ball joint is a link whose ends sit off the centres, with three equations instead of one, in the same group solver.
- The search for close pairs, the passes and the link solver are not optimized.
