# Order-free solver

Code: `crates/latch_core/src/collision/order_free/`. Tests: `crates/latch_core/tests/order_free_*.rs`. Demo videos: `cargo run --release -p latch_core --example order_free_two_server -- OUT.mp4` and the same with `sizes_masses_chain` and `small_between_big` (need `ffmpeg` with libass).

Switch it on with `ResolverConfig { order_free: true, .. }`. It is off by default, and then the resolver gives the same bits as before. Every grain needs a `scheduler::Key`.

Spheres may have their own size and mass, and may be linked (see below). The default solver knows only equal spheres without links; with the switch off, a world that has such components is an error (`BodiesNeedOrderFree`), not a wrong result.

## What it is for

Two bodies touching is a relation. Solving it is plain arithmetic on the two bodies, so any server that cares about the result can do it, and no server has to own it, **provided every server gets the same bits**. The default solver cannot promise that: it updates grains one after another, so the answer depends on the visiting order, the ranks of keys among the local grains and where regions are cut.

## How it works

After estimating impact impulses, each tick makes a fixed number of ordinary passes (`iterations`, 10 by default). A pass computes every body's new state from the state the previous pass left, never from a state already updated in the same pass.

| Rule | Why |
|---|---|
| A pass reads only the previous pass | No visiting order exists that could matter, and a push travels exactly one neighbour per pass |
| Both sides compute a relation the same way and get opposite pushes | Any server may solve it |
| Everything is computed in whole numbers (lengths in 1/256 unit) | Integer sums do not depend on order, float sums do |
| Ties go by `Key` | Storage rows differ between servers |
| Which bodies may touch is decided from the state at the start of the tick | Every server that has both bodies agrees |
| The "is it at rest" and "does it wake a sleeper" checks read the pass before the last | Otherwise influence would travel one neighbour farther than the passes |
| Waking climbs at most `iterations` bodies per tick | The default solver wakes a whole pile at once, which no fixed copy depth could cover |

A body pushed by several others at once would overshoot if each push acted alone, so each relation corrects only its part (mass splitting, Tonge et al. 2012). The number of pushes is taken from the passes before.

All arithmetic is fixed point ([same-bits.md](same-bits.md)). Rounding is to the nearest value with halves away from zero, so both sides of a relation round to opposite pushes. A sphere's diameter and the contact margin together are at most 40 m (`SphereParams::LARGEST`); beyond that the resolver returns an error.

The solver's own arrays are not in storage order. From 1,024 bodies on, after copying the bodies out of the world, it sorts them along a curve through the cells of a grid (`cell_order.rs`), its own and a neighbour's copies apart, so that bodies near each other in space are near in memory, and writes the results back through the same index. That order comes from the positions at the start of the tick. It cannot change a result, because no order can. The pair search (`pair_grid.rs`) puts each body in one cell of a grid for its size, looks into the cells around it, and tests every pair it finds with the same rule as always, so the grid cannot change which pairs are related.

The solver's own arrays are not in storage order. After copying the bodies out of the world it sorts them along a curve through the cells of a grid (`cell_order.rs`), its own and a neighbour's copies apart, so that bodies near each other in space are near in memory, and writes the results back through the same index. That order comes from the positions at the start of the tick. It cannot change a result, because no order can. The pair search (`pair_grid.rs`) puts each body in one cell of a grid for its size, looks into the cells around it, and tests every pair it finds with the same rule as always, so the grid cannot change which pairs are related.

## Places and momentum

A pass solves two things side by side for every body: **where it ends** (nothing overlaps at the end of the tick) and **how fast it leaves** (momentum). They need different rules:

- A body's end stays within half the contact margin of its path, so that bodies not found as neighbours cannot touch. The momentum is not cut. (The first version of this solver cut both and lost momentum in fast hits: 3,000 units/tick became 1,169.)
- Momentum is shared by the true masses, so a hit keeps it. Places are shared as if no body were more than 2 times as heavy as the other: with the true ratio, two trucks would need thousands of passes to find out that the pebble between them cannot get away.
- For its place, every body makes up its own share of what is missing, whatever else pushes the other one. Wishes that point the same way are divided by how many do; those across or against each other are not. (Both used to wait for the one with more neighbours. A big sphere has many, so the small one could not get out from under it.)
- One pass makes up 0.6 of a missing distance. With all of it piles tremble.
- A body takes the whole correction of a resting contact with one below it only if that one is itself held up: it began the tick not falling, or was lifted by the previous pass. Otherwise a heavy ball would be carried by grains that are still falling. Without the first half of that rule a free-standing pyramid slumps.

## Sizes and masses

`SphereBody { diameter, mass }` is an optional component. Without it a sphere has `SphereParams::diameter` and mass 1. `SphereBody::IMMOVABLE` as mass: moves by its own velocity only, through walls, whatever it meets.

Velocities are stored in whole units per tick (10 µm) with the part below one unit in `GrainMotion::frac` (1/256 unit). A body moves by whole units, so the part below one waits until it makes a whole unit; the solver works with the exact velocity, both parts together, and stores it exactly. The table below was measured when only whole units were kept: 1:1,000 at 300 units/tick should give the heavy one 0.6, which was stored as 0 or 1.

## A light body among heavy ones

Hits have no bounce: what meets goes on together. So if a heavy body hits a light one that touches a second heavy one, all three must go on at `M·v / (2M + m)`.

Solved one contact at a time, the light body passes on no more than its own momentum per pass, and the second heavy body hears next to nothing of the first. So in a pair in which one body has at least twice the mass of the other, **the lighter one solves all its contacts with heavier ones at once** (`light_body.rs`): it looks for the one motion at which all pushes on it balance, a small convex problem with one exact answer, its contacts sorted by key. It leaves each heavier neighbour its push, which that one takes in the next pass. This exchange still travels one neighbour per pass.

Ground that moves up does not count as ground here, or light bodies on their way up could lift any weight.

## Sleep and support

Wake a resting body when keeping it fixed would block a normal impact, prevent relief of excess compression or leave it without a support it relied on.

- A direct strike has relative speed into the swept contact normal greater than `wake_speed`. An existing overlap can give a touch time of zero even for a sliding or separating pair. Only the closing component counts. The joint impact estimate can also move a sleeper. Either way a struck body moves this tick and resets its own rest counter. A placement correction can point the other way. Counting that adjustment as another strike kept waking settled contacts in the pile tests.
- A sleeper yields next tick if it overlaps an awake neighbour beyond the rest allowance. It also yields if it overlaps an awake neighbour already squeezed beyond that allowance by another awake body.
- A lower body supports an upper one if a free step under gravity would encounter it. If that was true at the start but is no longer true after the lower body's movement, wake the upper one, even for slow withdrawal. Use the penultimate pass and round the movement to stored units, leaving one neighbour step for the wake. A strike on the lower body need not remove the support. Recheck what rests on each newly woken body as it moves.
- An explicit wake box or a change of floor can invalidate the base of a whole stack. This starts a support walk through both awake and sleeping bodies, at most `iterations` edges per tick. Only this walk marks sleepers with `REST_WOKEN` to continue it. A small gap that gravity closes in one step can still carry this walk.

Two neighbours can both enter sleep on the same pass. Each knows its own final step and only the other's penultimate step. In addition to the usual rest check, each takes at most half the remaining room along the starting normal on the tick it would sleep. Let d be the starting distance and m the touching distance less the permitted overlap. If each rounded step closes by less than (d − m)/2 along that normal, the final separation projected onto it exceeds m, so the actual distance does too. With zero overlap allowance, equality is allowed. This protects against both bodies rounding inward without adding another copy hop. It can delay sleep when neighbours move together.

With gravity and sleeping on, the 15 original piles in `order_free_size_sleep` all slept by tick 1,500. So did 20 new equal-mass and 20 new mixed-mass piles of 2,880 spheres. Their positions, velocities and rest counts were unchanged at tick 3,000. Worst final overlaps in the new piles were 4.959% and 4.939% respectively. Run the ignored `follow_piles_through_three_thousand_ticks` measurement to repeat those falls and an additional compression case.

**Sleeping bodies are not looked at.** A tick in which nothing moves, wakes or is linked returns the world as it is. Otherwise the tick searches and solves only the *active set* (`order_free/active.rs`): every body that is not still (asleep, or immovable and not moving), and the still ones within a few neighbour steps of them: two steps as a rule, `impact_reach + 1` in a tick where the strike estimate can run, `iterations` in a tick where a support wave starts. The result is the full solve's, bit for bit: a sleeper that is not struck ignores every neighbour that began the tick still, so the ones left out cannot matter to it; after the solve the outermost layer is checked, and if one of its bodies was struck the set grows and the tick is solved again. The set depends only on the tick's bodies, never on thread count or memory order, and tests compare it with the full solve on random scenes. `ResolverStats::contacts` counts the pairs among the bodies searched. The set is used when at least one body in eight is still.

## Links

`DistanceLink { a, b, length }` keeps two spheres' centres at `length`. It is an entity of its own with a `Key` and no position, has no state, and belongs to the owner of the sphere with the smaller key (`relation_owner`). Linked spheres do not collide with each other. A link to a sphere that is not there does nothing. A schedule must declare `looks_up` for `SphereBody` and `DistanceLink`.

Solved one by one, links would need as many passes as the chain has links, and a heavy ball at the end far more. So **all links that hang together are solved at once**, exactly, as one system of equations (a direct solver, rows ordered by key, hence the same bits everywhere). Its cost grows with the length for a chain, faster for nets. The free swing of a group uses the RATTLE scheme from molecular dynamics in up to 64 small steps per tick; it keeps length and energy. An immovable sphere does not join the groups hanging on it.

A group sleeps and wakes as a whole.

## Strikes on several light bodies

Two light bodies can each give up almost all their speed and still pass very little momentum to the far heavy body. At 1,000:1 with three lights and an initial speed of 300, even 40 passes left the two ends at 200 and 100 after 600 ticks without sleep. With sleeping on, a neighbour can also act as a wall before the strike reaches it.

Before the ordinary passes, `impact.rs` searches from moving bodies closing on neighbours of equal or smaller mass. A body being pushed from behind leaves the search to the one pushing it. Normally the contact must close faster than the wake threshold. In an already touching load, both bodies can be moving faster than that along the normal with only a small difference in speed. Then the threshold drops to at most 1% of the moving body's speed. Counting even the smallest rounding differences as separate strikes split a moving row into competing estimates.

The first edge uses the swept contact at the time of the first hit. Each further edge must start within the contact margin. Project the incoming speed onto each normal and stop when the result falls to the wake threshold. Include the load behind the strike while it presses forward. Across a positive gap the pair must not be separating. Advance their free paths to the predicted arrival time, sweep at the transmitted speed relative to the target and add the delay. Reject arrivals beyond this tick. The load coming from behind must close a gap by its own motion. The nearest strike in hops claims a body, with ties by strike key. From one strike keep the earliest route in that layer, then the strongest, then the lowest predecessor key. Only the chosen incoming edge adds a predicted constraint across a gap. This is a forecast. It can share momentum while some space remains between bodies.

A light body with a heavier neighbour and either a comparable neighbour or a sleeping state calls for a joint estimate. Other contacts keep their ordinary starting state. The estimate uses the same rule in piles, on the floor and in flight.

For each such group, sort bodies and contact pairs by key. Minimize kinetic energy over nonnegative normal impulses using projected conjugate gradients in whole numbers. A direction changes both velocities by opposite impulses divided by the true masses. Stop a step at the first impulse that would turn negative and restart there. Each step costs linear time in the bodies and contacts, with at most 128 steps. A touching wall has zero inverse mass. The solver gives each body its estimated velocity, wakes sleepers whose velocity changes and advances from first touch for a common time limited by half the search margin. Round to 1/256 unit. If that would leave the group more kinetic energy than it had (whole numbers, with the velocities below one unit), round toward zero instead, and if that is still more, leave the group as it was (see "What the record can and cannot make"). Then run all the usual passes, including friction, links and sleep checks.

A later push can put two bodies on crossing paths, particularly on the tick after a bend. A correction across a path runs out of room at half the margin per body. When predicted penetration along the normal exceeds the combined margin, the placement solve shortens the path instead. For first touch at t and error e, keep t + (1 − t) × margin / (2e) of the travel. At equal fractions on both paths the remaining normal error is half a margin. Use the earliest such limit over all neighbours and repeat on subsequent passes, leaving the final one for ordinary correction and friction. The shortened segment stays inside the swept envelope. Different neighbours may set different limits, so this is not a guarantee against crossing. Momentum still gets the ordinary paired impulses.

In `order_free_impacts.rs`, straight horizontal rows on the floor start asleep except for the striker. With gravity −50, no friction or damping loss, masses 10, 100 or 1,000 against 1 and speeds 300 or 3,000, all bodies shared the rounded common speed on impact for 1 through 6 and 12 lights. Peak overlap was zero. At 1,000:1 and 3,000 with three lights it used to be 77.15%. In the original free row of three it fell from 77.7% to zero.

At 1,000:1, all 30 floor rows with 3, 6 or 12 lights and gaps of 1, 10, 50, 100 or 400 reached 95% by tick 18 at 300 or tick 10 at 3,000. The largest overlaps were 2.65% and 9.65% respectively. In the original three-light bend at 3,000, peak overlap fell from 16.19% with the first estimate to 0.03%. At three angles with friction 0 or 0.2 the largest fast peak was 6.66%. None of these rows crossed in 601 ticks.

The default reach is the smallest tested that gave every length from 1 to 26 lights at least 95% by tick five at both speeds. For fewer copies, R = 13 shares speed on impact through 12 lights but reached 79.55% compression somewhere in that longer sweep. At ten passes, R = 4, 7, 10, 13, 16 and 20 give 24, 33, 42, 51, 60 and 72 hops respectively. Run the ignored `measure_reach` test for individual lengths and `order_free_cost` with `REACH` and optionally `SETTLE=1` for timings.

The following sweep uses 1,000:1 straight rows on a floor with sleeping on, no friction or damping loss and ten passes. The first length column gives the last length with all speeds equal to the rounded common speed on the first tick. The next three give all lengths reaching 95% at the far end. Peaks cover 20 ticks. Times in the last column predate the sleep changes and are medians of three separate runs of 20,000 active mixed spheres per reach, independent of the row speed. Differences between settings were smaller than the variation between runs.

| R | Hops | Speed | Shared on hit through | By 2 | By 5 | By 20 | Peak 1–12 / 1–26 (%) | Mixed ms |
|---:|---:|---:|---:|---|---|---|---|---:|
| 4 | 23 | 300 | 3 | 1–3 | 1–3 | 1–3 | 10.7 / 11.2 | 55.80 |
| 4 | 23 | 3000 | 3 | 1–3 | 1–3 | 1–3 | 37.4 / 75.3 | 55.80 |
| 7 | 32 | 300 | 6 | 1–6, 8 | 1–11 | 1–13 | 7.1 / 14.75 | 51.50 |
| 7 | 32 | 3000 | 6 | 1–6, 8 | 1–13 | 1–13 | 6.25 / 99.35 | 51.50 |
| 10 | 41 | 300 | 9 | 1–13 | 1–18 | 1–19 | 3.05 / 13.9 | 56.81 |
| 10 | 41 | 3000 | 9 | 1–14 | 1–19 | 1–19 | 3.85 / 79.65 | 56.81 |
| 13 | 50 | 300 | 12 | 1–19 | 1–20 | 1–20 | 0.0 / 7.2 | 59.23 |
| 13 | 50 | 3000 | 12 | 1–20 | 1–20, 22–23 | 1–20, 22–23 | 0.0 / 79.55 | 59.23 |
| 15 | 56 | 300 | 14 | 1–23 | 1–24 | 1–24 | 0.0 / 6.6 | 55.09 |
| 15 | 56 | 3000 | 14 | 1–24 | 1–25 | 1–25 | 0.0 / 79.1 | 55.09 |
| 16 | 59 | 300 | 15 | 1–25 | 1–26 | 1–26 | 0.0 / 3.75 | 55.47 |
| 16 | 59 | 3000 | 15 | 1–26 | 1–26 | 1–26 | 0.0 / 3.85 | 55.47 |
| 20 | 71 | 300 | 19 | 1–26 | 1–26 | 1–26 | 0.0 / 3.55 | 56.97 |
| 20 | 71 | 3000 | 19 | 1–26 | 1–26 | 1–26 | 0.0 / 3.85 | 56.97 |

Equal masses skip the estimate but still check the placement limit. Profiling 100,000 active equal grains showed that computing the swept contact separately for placement and momentum was expensive. Inlining `PairState::touch` lets each caller use only the fields it needs. Five paired release runs on an M1 Max gave 179.24 → 165.72 ms per tick for active equal grains and 53.01 → 53.02 for 20,000 active mixed spheres, excluding copying. With identical settled beds and 20 bodies still falling, times were 43.50 → 41.77 and 8.65 → 8.93 respectively. These are medians of 50-tick medians. All four scene checksums matched between builds.

## Impact records

An estimate reaches R bodies from a strike and starts anew every tick. A body at its far edge used to meet the rest of a long row as if it were alone, though a truck stood behind it. Beyond the reach a slow push crossed only by ordinary passes, about 0.03 units of speed per tick at the far end (#63).

Every body therefore stores an `ImpactRecord` (32 bytes in `GrainMotion::record`, copied with the velocity; `GrainMotion` is 56 bytes, 40 without the record):

- `behind` (`u32`): the mass of the bodies that push it, itself included. A strike's estimate sets it: sort the members by their whole-number position along the striker's motion and add up the masses from the striker on; members level with each other get the same value. A touching neighbour (within the contact margin) with a smaller nonzero value is one of the bodies that push this one.
- `ahead` (`u32`): the mass of the bodies it pushes, itself left out, counted the same way from the far end.
- `held` (`[i32; 3]`, mass × 1/256 units per tick) and `budget` (`u64` in two `u32`, mass × (1/256 unit)²): momentum that the bodies behind have given up for bodies ahead that no estimate has reached yet, and the energy that may be used with it. Held momentum is in no body's velocity.
- `waited` (`u32`): ticks since the oldest part of `held` left the bodies.

The next tick's estimate uses the records in three ways.

1. Pushers join the group of the body they push while the reach lasts, with a contact that lets them come closer by the gap between them and no more. Rounding leaves gaps of up to 42 units inside a row that moves as one.
2. A member that pushes bodies outside its group gets them as one extra body in the solve, with their recorded mass (`ahead` of the neighbours it pushes, as cut this tick). What the solve gives that body is taken from the members now and stored as `held` on that member.
3. A body that holds starts next tick's estimate over the bodies it pushes (after real strikes, before strikes that are only rounding between bodies of one row) and hands them their part. The push moves R bodies per tick, and nobody has momentum that was not given up first.

Placement shares also use the mass behind each side, still capped at 2:1.

**When a record ends.** At the start of each tick it is cut to what still touches the body, from stored state of the body and its neighbours only. No pusher and nothing pushed within the margin: the record is cleared. `behind` is at most the body's own mass plus its pushers' as they are now, so a broken row forgets the far part one body per tick. A body that is asleep, falls asleep, is immovable, or moves faster than the contact margin per tick has no record. Sleeping bodies count as mass the usual way: the strike wakes them and its estimate records them.

**Two limits.** A group with any member faster than the margin per tick keeps no records. The estimate holds its members to half the margin in the tick of a hit, and a push handed on from outside would run through them. A strike along gravity (within 60 degrees) keeps no records either. That push is weight, which resting contacts carry already; with records of it a free-standing pyramid slumped from 13,735 to 4,260.

**The switch.** `ResolverConfig::impact_holds` is on by default. Off: no record is written or read, and the solver is the one before the records (the column "No records" below). Both make no momentum.

**Lending is removed.** The first two accounts of the record let the bodies of an estimate move at once on the account of the bodies behind its edge, which paid later (`impact_lends`, and a version capped by the row's energy, the default for a while). Neither is bounded: take the pusher out of the world, or let another strike stop it, and the row keeps what it was lent. Measured with 48 lights, 1,000:1, hit at 300, pusher removed after tick 2: it had given up 8,176, and the row ended with 145,165 more than that (32,101 with the cap), for good. A mode known to make momentum must not be selectable, so the code and its `owed` field (12 bytes per body) are gone; commit 09c0abf (on the branch before its rebase of 22 Dec 2026) has them.

### What the record can and cannot make

Steven's condition (2026-12-21): momentum above the start is acceptable only if it is proven to last only a few ticks. With the held push nothing is above the start at any tick, so there is no waiting period to prove. What follows says which parts of that are proven and which are only tested.

**Proven by construction** (whole numbers of what is stored, 1/256 units; the code is `solve_group` in `impact.rs` unless said):

1. *Momentum in an estimate.* Σ mass × velocity of the members + Σ `held` is the same after the estimate as before, exactly, on every axis on which no member touches a wall. Rounding leftovers are added to what is held or, below 1/256 of velocity per member, dropped.
2. *Energy in every estimate*, with or without a held push. Σ mass × speed² of the members + Σ `budget` does not rise. Both sums are worked out in `u128`. With a held push: if the members would end with more than they had plus the budget that came with the momentum handed to them, the attempt is thrown away and repeated with 63/64 of what the budget covers, then without handing anything on. Without one: an estimate whose rounding to 1/256 would leave the members more than they had is rounded towards zero instead (each member loses less than 1/256 unit of speed per axis), and if that is still more, it changes nothing.
3. *The velocities in these sums are exact.* The solver works with the stored velocity including the part below one unit (`GrainMotion::frac`). Before, that part rode along outside every sum and came back at the end of the tick: a body whose velocity an estimate changed by Δ gained 2 × mass × remainder × Δ that no check saw. That was the 4.3e-4 of the starting energy in one tick that the last report laid on the passes (measured again: 4.31e-4 of 4.10e-4 in the worst tick came from the estimate, the passes took energy out in that tick).
4. *Speed.* No member is handed more than brings it to the speed of the body that held, plus 2.5 units.
5. *A record only makes a push of the passes smaller.* In a pass, the push between a body that holds and one it holds for is the smaller of the push without the record and the push with the held part counted as received, along the same normal (`PairState::touch_by_momentum`, and the bound of the plane in `light_body`). It is never larger than without the record, never turned round and never started by it, and both sides find the same. So the passes with records are the passes without them with some pushes weakened; the record gives them nothing to make momentum or energy from. (Before, the record changed the relative velocity a pass saw in either direction; two pushes meeting head-on made a pass throw a body of mass 1 off at 13,920, strikers at 300.)
6. *Time.* No momentum is out of the bodies for more than 64 ticks (`HELD_TICKS`). A record's `waited` counts the ticks since the oldest part of what it holds left the bodies; what an estimate holds anew takes the greatest age handed into it. In the tick the age reaches 64 the estimate hands it to all its members alike, as far as rules 2 and 4 allow, and drops the rest; what no estimate released is not stored. Ordinary rows hold a push for 4 ticks (96 lights) to 13 (192 lights).

Everything else that touches `held` only removes it: no energy left, a holder asleep, immovable, faster than the margin per tick, or gone from the world.

**Not proven: the ordinary passes.** They are the same with and without records (rule 5) and are not exact: every push on a body is rounded to 1/256 unit of its velocity, each side on its own. For a body of mass 1,000 that is up to 1.95 units of momentum per push, and up to 2 × 1,000 × speed / 512 of energy. Measured after the changes above: the energy of bodies and budgets together rose in one tick by at most 1.85e-6 of the start in a free row of 48 lights, 8.9e-8 in an awake row on the floor, and not at all in the three other rows of `keeping_remainders_adds_no_energy_over_a_long_push` (limit there: 5e-6; it was 5e-4). This is tested, not proven.

*Why there is no check that throws a pass away.* The estimate can be checked because one estimate is a closed set of bodies that every server holding them solves alike. A pass has no such set: its energy is a sum over all bodies in the world, and a server holds only its own and copies near the border. A check on that sum would give two servers different answers, which is the one thing this solver may not do. A check per pair or per body does not exist either: the energy of several pushes on one body is not the sum of the pairs' (the body would have to know how many pushes its partner takes in the same pass, one neighbour farther than a pass may read), and a body that refused its part alone would break the pair's momentum. What a proof would need is exact momentum per push (velocities finer than 1/256 for heavy bodies) and the true number of pushes on both bodies of a pair; neither is in this change.

**Also outside the record:**

- *Sleepers at the edge of an estimate* take part of a strike without moving. A row of 48 sleeping lights loses 808 of 300,000 in the first three ticks, in the passes (771 before these changes; 16 for the same row awake and free).
- *Places.* Moving bodies out of overlaps lifts them. A struck pyramid gains up to 8.4% of its starting energy as height without records (20 wide, asleep, hit at 300) and up to 1.4% with them.
- *Masses in the records can count a body twice* in piles (several pushers). The ledger does not depend on them being right; how well the push is shared does.

#### Head-on

Two heavy bodies hit a row from both ends at 300 (`head_on_table`, 2,000 ticks). The row has no momentum along its length at the start and should end at rest. It does not, with or without records:

| Lights, row | With records: most / at the end | Without: most / at the end | Fastest body, with / without |
|---|---|---|---|
| 30, asleep or awake | 51,273 / 51,273 | 0 / 0 | 296 / 296 |
| 48, asleep | 87,249 / 52,348 | 217,375 / 217,190 | 295 / 299 |
| 48, awake | 150,816 / 0 | 201,346 / 200,925 | 384 / 563 |
| 96, asleep | 97,813 / 837 | 1,895 / 1,895 | 295 / 1,921 |
| 96, awake | 32,755 / 31,969 | 2,791 / 2,791 | 340 / 1,920 |
| 97, asleep | 94,338 / 330 | 20,973 / 184 | 295 / 2,313 |
| 97, awake | 84,598 / 26 | 1,703 / 1,699 | 295 / 2,014 |
| 192, asleep | 285,576 / 112,630 | 25,978 / 25,978 | 295 / 493 |
| 192, awake | 96,813 / 345 | 962 / 20 | 295 / 599 |

(Momentum of 300,000 a side; "most" is the largest sum of bodies and records at any tick.)

What happens: each strike's estimate reaches 16 bodies, so each end is solved as if the middle were free, and the two heavy bodies go on towards each other at about 293. The row between them jams. Each side then loses its push on its own: a heavy body whose place no longer moves falls asleep and its remaining momentum goes with it, and a push that is held and cannot be handed on is dropped when its energy or its 64 ticks run out. The two sides do not lose the same in the same tick, so the sum is not zero on the way, and it stays so if the row is still moving when the last push is dropped. It is a loss on each side: the sum never exceeds what one side brought (asserted), and the energy never rises (asserted; without records one row of 97 gains 6.1%).

Not reduced: which side loses more is decided by key order and by the tick each body falls asleep, and it changes with any detail (with a limit of 16, 64 or 256 ticks the sums at the end are 102,663, 301,031 and 175,154 over the ten rows; ordinary rows are the same with all three). Reduced: the light body that the passes threw out along the row (2,770 with 48 lights before; 1,920 to 2,313 without records) is gone with rule 5: nothing is faster than 384 with records.

A fix would have to stop two loads that meet beyond each other's reach in one estimate. That is the first item under "Not done yet", not the record.

#### Measured again on the whole-number solver (22 Dec 2026)

The figures above, and those under "The slow push" and "Head-on", were measured with the `f32` and `f64` solver. The records now run on the whole-number solver and the one-visit passes. The rules are the same; the estimate's energy search, shares and impulses are whole numbers too. What a body holds for those ahead is taken from the impulse of their contact, because a great recorded mass changes its velocity by less than 1/2^24 unit.

| Straight row, 1,000:1 | Before | Whole numbers |
|---|---|---|
| 48 lights at 300: lost / far end at 300 and 1,000 ticks / 95% / peak overlap | 992 / 146 and 146 / tick 9 / 3.75% | the same |
| 96 lights at 300 | 1,357 / 142 and 142 / tick 24 / 8.45% | 2,368 / 142 and 142 / tick 25 / 8.20% |
| 48 lights at 3,000: far end at 1,000 ticks, 95% | 1,169, never | 1,461, tick 316 |
| 96 lights at 3,000 | 1,410, tick 121 | 1,374, tick 111 |
| Head-on, ten rows: fastest body with / without records | 384 / 2,313 | 664 / 2,234 |
| Head-on: energy above the start | never with records | never, with or without |
| 20,000 bodies, 10,000 ticks: peak energy with / without records | 2.0196 / 2.0101 | 2.0074 / 2.0102 |

**The estimate gives what the `f64` one gave.** Both were run on the same 90,000 estimates of the wedged rows (`Whole` and `Plain`). They agree to the last stored digit in more than nine of ten and never disagree on whether the energy check passes. The rest are nearly all systems that both leave unfinished after 128 steps; neither is closer to the answer as a rule.

**Three tests fail at limits that one sample of a chaotic scene met before.** Measured over many lengths, the version before the port breaks the same limits:

| Test and limit | Before | Whole numbers |
|---|---|---|
| `a_whipping_chain_recovers`: worst stretch 15%. Chains of 36 to 67 links over it | 22 of 32 (most 67%); the base without records 25 of 32 | 24 of 32 (most 55%) |
| `keeping_remainders_adds_no_energy_over_a_long_push`: rise of 5e-6. Rows of 40 to 63 at 3,000 over it, asleep / awake | 17 / 17 of 24 (most 0.18) | 20 / 15 of 24 (most 0.042) |
| the same at 300 | none of 24 (most 3.4e-7) | none of 24 (most 3.0e-7) |
| `a_row_wedged_against_an_immovable_body_does_not_wind_up`: held at most the momentum of all bodies at the pusher's speed. Rows of 8 to 103 over it | 18 of 96 (most 18 times) | 35 of 96 (most 20 times) |

So two statements above hold for the measured rows only: that the passes raise energy by at most 1.85e-6 in a tick (rows hit at 3,000 do more), and that a wedged row holds no more than was brought. In the wedged rows energy never exceeded what the motor put in, in any of the 96. There the port is worse than before (35 rows against 18). Without records the two versions behave alike in these rows; why the records hold more on the new passes is not found.

#### The attacks

`order_free_push_bound.rs`; each asserts momentum with what is held never above what was brought, plus rounding of 0.5 units per unit of mass, and energy with budgets never above the start by more than 2e-4, unless said. Run any of them without records with `COMPARE=off`.

| Attack | Result with the held push |
|---|---|
| Pusher removed after tick 1 to 80, 48 and 96 lights | nothing made (lending made 145,165, capped 32,101) |
| Rows of 48, 96, 192 lights at 120 to 450, on the floor asleep and free, 1,500 ticks | never above the start |
| A motor sets the pusher back to 300 every tick, 3,000 ticks | only what the motor brings; nothing faster than 303; far end at 295 or more |
| Row wedged against an immovable body, motor every third tick, 3,000 ticks | energy never above what the motor put in |
| Strikes from both ends, 30 to 97 lights, asleep and awake, 2,000 ticks | energy never above the start; momentum see "Head-on" |
| Closed rings of 40 to 200, one or more heavy, free and on the floor, 3,000 ticks | energy never rises by more than 3e-4 of the start |
| Pyramids of 6, 12, 20 struck from the side at 120 to 3,000, awake and asleep | at most 1.4% above the start (8.4% without records) |
| Holders removed every 7th tick; friction and damping until all sleep | energy only falls; ends at rest with nothing held |
| Every body stopped while a push is on its way (96 and 192 lights) | nothing held 38 to 55 ticks later; the bodies got 0 to 19 of 1,437 to 4,722 |
| Longest hold, rows, head-on and wedged, 2,000 ticks | 4, 13, 63, 63, 63 ticks |
| Held push crossing a border between two servers, 96 and 192 lights, 7 places | same bits as one server |
| Held push with only equal bodies left, with and without unequal ones touching far away | same bits (before the rebase of 22 Dec it was not handed on when nothing unequal touched anywhere in what a server held) |
| 2,000 mixed bodies rammed from both sides, 1,500 ticks | most 0.9987 of the start |
| 20,000 mixed bodies rammed from both sides, 10,000 ticks (ignored test) | peak energy 2.0196 of the start against 2.0101 without records (the scene starts pressed together, and pushing it apart lifts it); limit 1% above the run without. The peak moves more with the scene than with the records: with 19,900 to 20,100 bodies it is 2.0101 to 2.0212 without and 2.0091 to 2.0196 with, lower with records in four of five. Fastest body 621 against 618; all asleep at the end |

#### The slow push

Straight rows on the floor, 1,000:1, hit at 300, sleeping on (`slow_push_table`; `ACCOUNT=off` for the column without records; common speed 146.5 for 48 lights and 143.1 for 96). "Lost" counts whole units of velocity, as the earlier columns did. With the part below one unit (from the traces of `trace_row`) the held push loses 808 with 48 lights and 1,651 with 96; before the hardening it lost 771 and 1,769.

| | Before #63 | No records (`impact_holds` off) | Capped lending (removed) | Lending (removed) | Held, before the hardening | **Held (default)** |
|---|---|---|---|---|---|---|
| 48 lights: lost of 300,000 at 300 / 1,000 ticks | 2,220 / 2,838 | 2,293 / 2,184 | 423 / 951 | 992 / 992 | −36 / −31 | 992 / 992 |
| far end at 300 / 1,000 ticks | 7 / 26 | 8 / 27 | 84 / 108 | 146 / 146 | 146 / 146 | 146 / 146 |
| far end at 95% of common speed | never | never | never | tick 4 | tick 7 | tick 9 |
| overlap, peak / at 1,000 ticks | | 21.25% / 18.30% | / 1.15% | / 0.00% | / 0.05% | 3.75% / 0.00% |
| energy above the start | never | never | never | 18.1%, 2 ticks | never | never |
| energy up in one tick, at most (of the start) | | | | | 4.3e-4 | 1.85e-6 |
| momentum above the start, at most | 0 | 0 | 30,367 | 143,297 | 39 (rounding) | 0 |
| momentum made if the pusher goes after tick 2 | 0 | 0 | 32,101 | 145,165 | 0 | 0 |
| 96 lights: lost at 300 / 1,000 ticks | | 2,934 / 2,082 | 1,301 / 1,475 | 2,368 | 1,346 / 1,346 | 1,357 / 1,357 |
| 96 lights: far end at 300 / 1,000 ticks | 0 / 6 | 0 / 6 | 22 / 50 | 142 / 142 | 143 / 143 | 142 / 142 |
| 96 lights: far end at 95% | never | never | never | tick 9 | tick 26 | tick 24 |
| 96 lights: overlap, peak / at 1,000 ticks | 41.60% / 39.75% | 41.10% / 39.00% | 61.25% / 2.80% | 4.45% / 0.00% | not measured / 0.00% | 8.45% / 0.05% |
| 48 lights hit at 3,000: far end at 300 / 1,000, 95% | | 1,464 / 1,464, tick 190 | 855 / 1,465, tick 391 | same | same | 872 / 1,169, never |
| 96 lights hit at 3,000: far end at 300 / 1,000, 95% | | 1,369 / 1,369, tick 123 | 1,241 / 1,241, never | same | same | 1,410 / 1,410, tick 121 |
| 48 lights, free (no floor): far end at 95% (the striker arrives at tick 183) | | never | never | tick 188 | tick 199 | tick 202 |

The column without records was measured again with the exact velocities (its figures in the last version of this table were 1,286 / 1,660 lost and 17.95% overlap).

Fast hits (3,000) get no record until the row has slowed below the margin per tick, and are pressed together completely on the way (peak overlap 100%) with or without records. Which of them then comes apart again is chance: with the exact velocities the row of 48 no longer does with records and now does without, and the row of 96 does in both.

Cost: `GrainMotion` is 56 bytes (40 without records, 64 with the lending field), one more copy hop (61), and 53.6 ms per tick for 20,000 falling bodies against 56.4 for the head before the hardening and 41.3 without records (`mixed_cost`, medians of four alternating runs each on the Windows machine while another job built on it: 49.6 to 54.4 and one of 82.9; 54.9 to 57.1; 36.9 to 45.2 and one of 85.2). On the quiet machine the last measurement was 49.9 against 38.8.

"Sleeper fix": a sleeper used to ignore a sleeper that the estimate struck in the same tick, while the struck one shared momentum with it. That momentum vanished. It was most of what the fast rows lost (20,656 of 3,000,000 before, 2,196 after) and is independent of the records.

Agreement: `a_recorded_push_across_a_border_agrees_with_one_server` cuts the 48-light row at four places, with the row awake or asleep and records on or off (`a_held_push_across_a_border_agrees_with_one_server` does it for the held push in 96 and 192 lights), and compares positions, velocities, remainders and records with one server, and two body orders on one and four threads. The slow-push table with and without records and the head-on table are the same line for line on an M1 Max and on a Windows x86-64 machine (62 lines), and the whole suite passes on both.

## Two servers

A server runs `RegionResolver::run_with_copies(world, copies)` (through `System::run_world_with_copies`): its own bodies plus copies of the neighbour's, as of the start of the tick. It solves all of them and keeps only its own. Results are never sent.

**Use `RegionResolver::copy_distance(largest, max_step)` even with sleeping on.** All servers must agree on P = `iterations` and R = `impact_reach`. These are independent. Increasing P improves ordinary relaxation without enlarging the initial search. R is the number of neighbour steps including the first hit. It defaults to 16. A longer load still gets estimates over the parts reached.

Let B be the largest diameter plus the nonnegative contact margin. Let S bound the length of a free step including gravity. A swept edge costs at most B + 2S in centre distance. For R ≥ 1 the worst dependency follows these steps, working backwards from the result.

1. Ordinary passes cost P swept edges. Wake and sleep checks that consult a neighbour read at most the penultimate pass. The separate wave from a previous wake also travels at most P edges.
2. A member needs its strike, up to R edges away. The strike needs the membership of every body it could reach, up to R more. The solve reads only the bodies claimed and constraints between them, including their walls.
3. A membership decision at depth k reads the preceding layer and previous claims. By induction it needs at most k edges back to candidate strikes. This adds up to R again. Key order between roots is independent of which other roots were copied.
4. Recognizing a candidate strike, including checking if it is already being pushed, takes one further swept edge.
5. That check reads the neighbour's impact record as cut at the start of the tick, which reads the neighbour's own neighbours within the margin: one more edge, never swept. The pushers just outside a group and their records lie within the same bound.
6. With a push that is held, the mass ahead of a member is read from the cut records of the bodies it pushes outside the group, which read their own neighbours: one more edge, never swept. Argued like step 5; no test shows it is needed.

Each of the three R-edge paths has at most one swept edge. All later steps use starting positions within B, even when a projected path could jump a wider gap. Thus for R ≥ 1,

> **hops = P + 3R + 3**
>
> **copy distance = (P + 3R + 3) × B + (P + 4) × 2S**

At P = 10 and R = 16 this is 61 hops. With B = 8,000 and S = 1,500 that means 530,000 units, down from 781,000 with the earlier 71 swept edges. Without the edge for the records (step 5) the bound is tight for this partition; that edge is argued, and no test shows it is needed. In `the_last_copy_can_decide_which_strike_claims_a_contact` two strikes can claim the same heavy body. One more neighbour pushes the competing strike, changing who wins. That changes the estimate at the opposite edge of the winning group. The last P passes carry the difference to the owned body. Copying exactly the stated number agrees and one fewer changes tick one. This tests graph depth. The distance in units is conservative.

With R = 0 the estimate is disabled and the distance is P × (B + 2S). When **all** spheres on **all** servers have equal mass, `copy_distance_for_equal_masses` gives the same bound. In both cases use at least two hops when sleeping is on, because a squeezed pair may wake a third body. The measured distances below are scene specific.

**A linked group counts as one body, however long it is.** If any sphere of it is within the distance, copy all of its spheres and links, and then everything within the rest of the distance of *any* of them. A pull passes through a whole chain within a pass, so no number of links short of all is enough.

| Scene, 10 passes | Copied | First tick that differs |
|---|---|---|
| Queue of touching spheres 1.6 to 9 m wide, each twice as heavy as the next | up to the centre of the tenth (42.4 m) | never (3,000 ticks) |
| same | 10 µm less | 0 |
| Mixed pile of 1,200 (masses 1 to 1,280) | by the rule (514,000 units) | never (600 ticks) |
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

- **Transmission through light bodies remains local.** Two scenes can agree inside the copy distance and have different masses at the unseen end. Their exact common speeds differ. Competing strikes can also divide a load. At 1,000:1 and 3,000, 24 lights on the floor reached 1,480 at both ends on tick two (3.85% peak overlap). With 20 passes and the same reach, the ends still took two ticks. At 48 and 96 lights there were still crossings and 100% peak compression. At 300, the far end of both longer rows was stationary after 600 ticks and the 96-light row ended 41.70% compressed. With the combined wake rule, the fast 48- and 96-light rows flagged 39 and 388 crossings, up from 21 and 107 with the impact changes alone.
- **The ordinary passes are not proven to keep momentum and energy** (#63, see "What the record can and cannot make"): each push is rounded to 1/256 unit of velocity on each side, sleepers at the edge of an estimate take part of a strike, and no check can throw a pass away without breaking the agreement between servers. Measured rise of energy in one tick: at most 1.85e-6 of the start. Two loads that meet head-on beyond each other's reach jam and lose their momentum unevenly, with or without records. Fast hits get no record until the row has slowed below the margin per tick. The figures elsewhere in this document were measured before the solver worked with velocities below one unit.
- **Closing gaps and sideways motion are estimates.** The projected constraint can move a body before the gap closes. Only gaps inside the search margin are forecast after the first hit. In the 12-light row with gaps of 400 at 300, both ends reached 145 instead of the ideal rounded 149. In a bend, lights can leave the row, so a straight row's common speed is only a reference.
- **Sleep in arbitrary piles is unproven.** A moving support's final pass can differ from the penultimate one used to test withdrawal. The check uses one free step of gravity and does not solve for a static balance of forces across a group.
- **A falling pile still has deep presses for a moment**, about 30% of the small sphere's width, as it does with spheres that are all alike.
- **A chain that whips loses energy**: links that turn faster than 64 steps per tick can follow are held together at the expense of energy.
- **Linked groups are not copied by the engine yet.** `latch_net` chooses and sends the copies of single spheres ([border-exchange.md](border-exchange.md)); the tests here exchange groups by hand. Copying whole groups limits how much one chain may hold together: a net across a whole world would be copied to every server.
- **Two architectures tested**, x86-64 on Windows and arm64 on macOS, against recorded games ([same-bits.md](same-bits.md)).
- **Not combined with locked sleeping.** A locked block moves as one body however wide it is, so it needs one owner or a copy of the whole block.
- **Sleep**: one awake grain brings back the full neighbour search. Very deep piles (200 layers) still have a third awake after 1,500 ticks. A struck sleeping body moves in the same tick. A heavy body that drifts slower than `rest_speed` without gravity falls asleep and loses its momentum.
- **Falling piles are braked** by `linear_damping` as in the default solver.
- **Spheres only.** Capsules and boxes need orientation, angular velocity and inertia, several contact points per pair, and their own longest extent in the search box and in the copy distance (the rule itself stays). A ball joint is a link whose ends sit off the centres, with three equations instead of one, in the same group solver.
- The search for close pairs, the passes and the link solver are not optimized.
