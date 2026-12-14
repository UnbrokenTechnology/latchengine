# Order-free solver

Code: `crates/latch_core/src/collision/order_free/`. Tests: `crates/latch_core/tests/order_free_*.rs`. Demo videos: `cargo run --release -p latch_core --example order_free_two_server -- OUT.mp4` and the same with `sizes_masses_chain` and `small_between_big` (need `ffmpeg` with libass).

Switch it on with `ResolverConfig { order_free: true, .. }`. It is off by default, and then the resolver gives the same bits as before. Every grain needs a `scheduler::Key`.

Spheres may have their own size and mass, and may be linked (see below). The default solver knows only equal spheres without links; with the switch off, a world that has such components is an error (`BodiesNeedOrderFree`), not a wrong result.

## What it is for

Two bodies touching is a relation. Solving it is plain arithmetic on the two bodies, so any server that cares about the result can do it, and no server has to own it, **provided every server gets the same bits**. The default solver cannot promise that: it updates grains one after another, so the answer depends on the visiting order, on storage rows and on where regions are cut.

## How it works

After estimating impact impulses, each tick makes a fixed number of ordinary passes (`iterations`, 10 by default). A pass computes every body's new state from the state the previous pass left, never from a state already updated in the same pass.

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

The arithmetic of one ordinary push is `f32` with only `+ - * /` and `sqrt`, which IEEE 754 defines exactly, and is rounded to fixed point before anything is added.

## Places and momentum

A pass solves two things side by side for every body: **where it ends** (nothing overlaps at the end of the tick) and **how fast it leaves** (momentum). They need different rules:

- A body's end stays within half the contact margin of its path, so that bodies not found as neighbours cannot touch. The momentum is not cut. (The first version of this solver cut both and lost momentum in fast hits: 3,000 units/tick became 1,169.)
- Momentum is shared by the true masses, so a hit keeps it. Places are shared as if no body were more than 2 times as heavy as the other: with the true ratio, two trucks would need thousands of passes to find out that the pebble between them cannot get away.
- For its place, every body makes up its own share of what is missing, whatever else pushes the other one. Wishes that point the same way are divided by how many do; those across or against each other are not. (Both used to wait for the one with more neighbours. A big sphere has many, so the small one could not get out from under it.)
- One pass makes up 0.6 of a missing distance. With all of it piles tremble.
- A body takes the whole correction of a resting contact with one below it only if that one is itself held up: it began the tick not falling, or was lifted by the previous pass. Otherwise a heavy ball would be carried by grains that are still falling. Without the first half of that rule a free-standing pyramid slumps.

## Sizes and masses

`SphereBody { diameter, mass }` is an optional component. Without it a sphere has `SphereParams::diameter` and mass 1. `SphereBody::IMMOVABLE` as mass: moves by its own velocity only, through walls, whatever it meets.

Velocities are stored in whole units per tick (10 µm), so a body's momentum is known to half a unit times its mass. That is the limit in the table below: 1:1,000 at 300 units/tick should give the heavy one 0.6, which is stored as 0 or 1.

## A light body among heavy ones

Hits have no bounce: what meets goes on together. So if a heavy body hits a light one that touches a second heavy one, all three must go on at `M·v / (2M + m)`.

Solved one contact at a time, the light body passes on no more than its own momentum per pass, and the second heavy body hears next to nothing of the first. So in a pair in which one body has at least twice the mass of the other, **the lighter one solves all its contacts with heavier ones at once** (`light_body.rs`): it looks for the one motion at which all pushes on it balance, a small convex problem with one exact answer, its contacts sorted by key. It leaves each heavier neighbour its push, which that one takes in the next pass. This exchange still travels one neighbour per pass.

Ground that moves up does not count as ground here, or light bodies on their way up could lift any weight.

**A squeezed body wakes sleepers.** A sleeper does not give way to what leans on it, so a small sphere between it and a heavy one stayed pressed in for good. Now a body that began the tick pressed into another awake one, by more than a resting pair may be, wakes the sleepers it touches.

## Links

`DistanceLink { a, b, length }` keeps two spheres' centres at `length`. It is an entity of its own with a `Key` and no position, has no state, and belongs to the owner of the sphere with the smaller key (`relation_owner`). Linked spheres do not collide with each other. A link to a sphere that is not there does nothing. A schedule must declare `looks_up` for `SphereBody` and `DistanceLink`.

Solved one by one, links would need as many passes as the chain has links, and a heavy ball at the end far more. So **all links that hang together are solved at once**, exactly, as one system of equations (a direct solver, rows ordered by key, hence the same bits everywhere). Its cost grows with the length for a chain, faster for nets. The free swing of a group uses the RATTLE scheme from molecular dynamics in up to 64 small steps per tick; it keeps length and energy. An immovable sphere does not join the groups hanging on it.

A group sleeps and wakes as a whole.

## Strikes on several light bodies

Two light bodies can each give up almost all their speed and still pass very little momentum to the far heavy body. At 1,000:1 with three lights and an initial speed of 300, even 40 passes left the two ends at 200 and 100 after 600 ticks without sleep. With sleeping on, a neighbour can also act as a wall before the strike reaches it.

Before the ordinary passes, `impact.rs` searches from moving bodies closing on neighbours of equal or smaller mass faster than the wake threshold along the contact normal. A body being pushed from behind leaves the search to the one pushing it. Starting at the first hit, the search follows touching contacts up to twice the pass count in front of the strike and back through the load behind it while those contacts are not separating. At each hop the estimated speed is multiplied by the absolute projection of the strike direction onto the contact normal. The search stops where this drops to the wake threshold. The nearest strike claims a body, with ties by key and the strongest route from that strike kept. A longer row still gets the solve over the part reached.

A light body with a heavier neighbour and either a comparable neighbour or a sleeping state calls for a joint estimate. Other contacts keep their ordinary starting state. The estimate uses the same rule in piles, on the floor and in flight.

For each such group, sort bodies and contact pairs by key. Minimize kinetic energy over nonnegative normal impulses using projected conjugate gradients in `f64`. A direction changes both velocities by opposite impulses divided by the true masses. Stop a step at the first impulse that would turn negative and restart there. Each step costs linear time in the bodies and contacts, with at most 128 steps. A touching wall has zero inverse mass. The solver gives each body its estimated velocity, wakes sleepers whose velocity changes and advances from first touch for a common time limited by half the search margin. Round to 1/256 unit and run all the usual passes, including friction, links and sleep checks.

In `order_free_impacts.rs`, straight horizontal rows on the floor start asleep except for the striker. With gravity −50, no friction or damping loss, masses 10, 100 or 1,000 against 1 and speeds 300 or 3,000, all bodies shared the rounded common speed on impact for 1 through 6 and 12 lights. Peak overlap was zero. At 1,000:1 and 3,000 with three lights it used to be 77.15%. In the original free row of three it fell from 77.7% to zero.

On an M1 Max, three alternating main/branch pairs of `measure_time` gave median tick times of 44.4 → 55.0 ms for 20,000 mixed spheres (+23.9%) and 156.9 → 153.5 ms for 100,000 equal grains. The equal-mass solve skips this search. These timings exclude copying.

## Two servers

A server runs `RegionResolver::run_with_copies(world, copies)` (through `System::run_world_with_copies`): its own bodies plus copies of the neighbour's, as of the start of the tick. It solves all of them and keeps only its own. Results are never sent.

**Use `RegionResolver::copy_distance(largest, max_step)` even with sleeping on.** The impact search adds to the ordinary passes. For P passes let R = 2P. Identifying a strike takes one neighbour. Deciding who claimed any given body takes another R. A strike needs these decisions for every body within R, and its estimate can affect any body within R of the strike. Counting one neighbour per step gives 1 + 3R + P = 7P + 1 neighbours, or 71 at the default 10 passes.

> **copy distance = (7 × iterations + 1) × (largest diameter + contact margin + 2 × longest step of any body in one tick)**

This is a worst case. When **all** spheres on **all** servers have equal mass, `copy_distance_for_equal_masses` gives the old P-hop bound because no joint estimate can occur. Their measured distances below are scene specific.

**A linked group counts as one body, however long it is.** If any sphere of it is within the distance, copy all of its spheres and links, and then everything within the rest of the distance of *any* of them. A pull passes through a whole chain within a pass, so no number of links short of all is enough.

| Scene, 10 passes | Copied | First tick that differs |
|---|---|---|
| Queue of touching spheres 1.6 to 9 m wide, each twice as heavy as the next | up to the centre of the tenth (42.4 m) | never (3,000 ticks) |
| same | 10 µm less | 0 |
| Mixed pile of 1,200 (masses 1 to 1,280) | by the rule (781,000 units) | never (600 ticks) |
| same | 8,000 units | differs |
| Chain of 30 links, ball 100, swinging across the border | all 31 spheres | never (1,500 ticks) |
| same | 29 / 20 / 10 of 31 | 280 / 167 / 56 |
| Chain pulled over 900 grains | group rule, 30,000 units | never (450 ticks) |
| same | 30,000 units, its spheres one by one | differs |
| Row of touching spheres, masses 1,000 and 1 in turn | the ten nearest | never (2,000 ticks) |
| same | the nine nearest | 0 |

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

Historical measurements before the joint impact estimate come from `order_free_quality.rs` and `order_free_mixed_quality.rs` (ignored tests). M1 Max, other jobs running (load about 10), so times are rough. Overlap is in percent of the smaller sphere.

Equal spheres, which the default solver can run too:

| | Default, 10 passes | Order-free, 10 | Order-free, 20 |
|---|---|---|---|
| Pyramid of 10 layers, free-standing, 2,000 ticks | stands | stands | stands |
| Silo of 50 layers, worst overlap (worst of 3 piles) | 18% | 7% | 7% |
| Same, average overlap at rest | 0.13% | 0.16% | 0.07% |
| Queue pushed at 20 m/s, worst overlap | 41% | 6% | not measured again |
| Momentum of a queue 5 / 100 ticks after a hit | 103 / 12% | 100 / 100% | 100 / 100% |
| Two spheres hit at 300 / 3,000 / 20,000 units/tick: momentum left | 118 / 38 / 6% | 100 / 100 / 100% | |
| 100,000 grains awake, ms per tick | 62 | 140 | 253 |

Before sizes, masses and links the order-free time was about 90 ms: places and momentum are now two solves per contact. Solving light bodies' contacts at once and sharing out places anew added about a fifth to a third for equal grains (measured side by side on a busy machine: 171 to 188 ms before, 208 to 248 after). 20,000 spheres of mixed masses take about 2.4 times as long as before (23 to 27 ms, now 60).

Sizes and masses, order-free only:

| Momentum left after a hit, striker : struck | 300 units/tick | 3,000 | 20,000 |
|---|---|---|---|
| 1:10 / 10:1 | 101 / 100% | 100 / 100% | 100 / 100% |
| 1:100 / 100:1 | 108 / 100% | 101 / 100% | 100 / 100% |
| 1:1,000 / 1,000:1 | 7 / 100% | 110 / 100% | 101 / 100% |

What is missing or too much is the rounding of the heavy body's velocity (at most half a unit).

A ball of 100 or 1,000 grain masses, set on or dropped 10 diameters onto 1,152 grains: worst overlap 5%, 1 to 3% at rest, does not sink, sleeps.

2,880 mixed spheres (three piles, 1,500 ticks), falling into a box, before and after the light body solved its contacts at once:

| | Worst overlap, for a moment | Ticks with a pair over 25% | At the end, worst | average |
|---|---|---|---|---|
| 10 passes, before | 61 to 80% | 92 to 201 | 4 to 19% | 0.5 to 0.6% |
| 10 passes | 22 to 34% | 0 to 3 | 2 to 4% | 0.2% |
| 20 passes, before | 40 to 62% | 9 to 17 | 3 to 5% | 0.3% |
| 20 passes | 18 to 24% | 0 | 2 to 3% | 0.1% |
| 10 passes, spheres all alike in the same fall | 38% | 7 to 11 | 2 to 3% | 0.2% |

So 10 passes do for mixed piles as well as for equal spheres. In 14 mixed piles no sphere came more than half its width into another or through between two others; before, that happened 9 to 52 times in each of three.

A heavy body (mass M, speed 300) hits a light one (mass 1) that touches a second heavy one; speed of the two heavy ones:

| M | Should be | Before, 1 / 100 / 600 ticks later | Now, from 1 tick later |
|---|---|---|---|
| 10 | 142.9 | 212, 75 / 144, 143 / 144, 143 | 143, 143 |
| 100 | 149.3 | 287, 12 / 159, 140 / 159, 140 | 150, 150 |
| 1,000 | 149.9 | 298, 2 / 248, 52 / 248, 52 | 150, 150 |

Chains of 10, 50 and 200 links, with an end ball of mass 1 or 100:

| | Worst stretch | Energy after 1,000 / 5,000 ticks | ms per tick, 10 / 50 / 200 links |
|---|---|---|---|
| Hanging | 0.000% | | 0.2 / 0.4 / 1.0 |
| Released 30° from the vertical | 0.07% (0.2% once, 200 links hitting themselves) | 97 to 101% / 93 to 103% | 0.3 / 0.5 / 1.2 |
| Released from the horizontal: whips and hits itself | 0.1 to 11%, over 1% in at most 63 of 5,000 ticks, 0.06% at the end | 37 to 72% / 18 to 60% | 0.3 / 0.6 / 1.8 |

More passes mean deeper copies: 20 passes allow for 141 neighbours.

Momentum is kept because a body's velocity is its displacement without the moving out of overlaps. The default solver takes the smaller of two motions, which loses speed in every chain of contacts.

## Not done yet

- **Transmission through light bodies remains local.** Beyond the search radius the far end can take more than one tick. At 1,000:1 and 3,000 with 24 lights on the floor the ends reached 1,480 on tick two with 10 passes (3.85% peak overlap) and 1,482 on impact with 20 passes (zero overlap). Two scenes identical within the copy distance can have different masses at the unseen end and thus require different common speeds. No finite copy depth can deliver both exact answers on the impact tick. In a bend, light bodies can escape sideways. At 1,000:1 and 3,000 the three-light floor bend reached 16.19% overlap on the following tick, up from 9.09%. Competing strikes split a pile into separate estimates. At 10 passes, 48 and 96 lights hit at 3,000 still reached 100% compression and crossed. With 96 lights at 300, final compression increased from 37.55% to 41.30%.
- **A pile of equal masses and very unequal sizes can tremble for good**: one of three had 1,800 of 2,880 spheres still awake after 3,000 ticks, moving up to 0.4 mm per tick. Making up 0.4 instead of 0.6 of a distance per pass cures it, but then small spheres are pressed in deeper and in one pile some went through.
- **A falling pile still has deep presses for a moment**, about 30% of the small sphere's width, as it does with spheres that are all alike.
- **A chain that whips loses energy**: links that turn faster than 64 steps per tick can follow are held together at the expense of energy.
- **Copies are chosen by the caller.** Nothing in `latch_net` sends them yet; the tests and the demos exchange them inside one process. Copying whole groups limits how much one chain may hold together: a net across a whole world would be copied to every server.
- **One architecture tested.** The arithmetic should give the same bits on any IEEE 754 machine, but no test compares two kinds of CPU.
- **Not combined with locked sleeping.** A locked block moves as one body however wide it is, so it needs one owner or a copy of the whole block.
- **Sleep**: one awake grain brings back the full neighbour search. Very deep piles (200 layers) still have a third awake after 1,500 ticks. A struck sleeping body moves in the same tick. A heavy body that drifts slower than `rest_speed` without gravity falls asleep and loses its momentum.
- **Falling piles are braked** by `linear_damping` as in the default solver.
- **Spheres only.** Capsules and boxes need orientation, angular velocity and inertia, several contact points per pair, and their own longest extent in the search box and in the copy distance (the rule itself stays). A ball joint is a link whose ends sit off the centres, with three equations instead of one, in the same group solver.
- The search for close pairs, the passes and the link solver are not optimized.
