# Locked sleeping

Code: `crates/latch_core/src/collision/` (`locked_sleep.rs`, `cluster_hits.rs`, `touch_links.rs`, `locked_cruise.rs`). Tests: `crates/latch_core/tests/locked_sleeping.rs`. Demo: `cargo run --release -p latch_runtime --example poc6_locked_sleep -- --out DIR`.

Switch it on with `ResolverConfig { lock_sleeping: true, .. }`. It is off by default, and then the resolver gives the same bits as before.

## The idea

Without it, a sleeping grain is an obstacle fixed in the world. Take the floor away and every grain wakes and is solved against its neighbours. With it, a sleeping grain is locked to its sleeping neighbours: the group is one body that follows one velocity.

## The rules

| | Rule |
|---|---|
| **Lock** | A grain sleeps as before (`SleepParams`: 30 ticks in a row of moving at most 1/50 diameter and overlapping at most 1/20). Sleeping grains whose centres are within 1 1/20 diameters, with the same velocity, form one cluster. |
| **Support** | A cluster is held while a chain of touching grains, asleep or awake, leads from it to a wall face that gravity pushes against (the floor). Side walls hold nothing: they have no friction here. |
| **Fall** | Without support, or once it moves, every grain of the cluster gets gravity and moves by the same whole number of units. No distance inside changes, and nothing inside is solved. |
| **Stop** | If a grain of the block would meet something solid during the tick (a wall, or a grain that stands on one), the whole block moves up to it, loses its velocity (contacts here never bounce), and **all its grains wake**. Awake grains that touch the block and move along with it stop too. |
| **Bump** | A loose grain in flight, or a smaller cluster, that hits the block frees the members within two diameters of the one it hits. The rest stays locked and is not slowed. |
| **Meet** | When two moving clusters meet, the smaller one unlocks completely and keeps its velocity (both do, if they are equally large). |

Why the block stops before it unlocks: if the grains wake with their fall speed and the solver has to stop them, 10 sweeps are far too few for a deep pile, and grains end up almost inside each other.

## State and determinism

The cluster has no state of its own. Its velocity is stored in its grains (position, velocity, rest counter), and everything else is worked out from them each tick, so snapshots, rollback and hand-overs need nothing new. Groups are found with a union-find whose root is always the smallest index, hits are minima and sets, and a cluster's name (`LockedCluster::key`) is the smallest `scheduler::Key` in it (the entity id if grains have no key). None of it depends on thread timing.

When every grain in the world is locked, `LockedCruise` skips the grid and the contact search: it checks that the stored state is what the last tick left, then adds the step to every position. The result is the same as the full tick's (`the_grains_alone_hold_the_state` compares them).

## Measured

Apple M1 Max, 10 threads, other jobs running (load about 15). Median ms per tick of the fall after the floor is removed; fall speed as a share of free fall at the end of it.

| Pile | Today | Locked |
|---|---|---|
| 1,000,000 stacked, all asleep | 327 ms, 7% | **0.8 ms, 100%** |
| the same plus one loose grain | not run | about 260 ms, 100% |
| 1,000,000 disordered, 42% asleep | about 720 ms, 3% | about 590 ms, 97% (median grain) |
| 36,000 disordered, 4 grains awake | 23 ms, 5% | 15 ms, 100% |

With all of 1,000,000 grains asleep, two ticks miss the 16 ms budget: the one that finds the support gone (253 ms) and the landing (158 ms). The 30 ticks until it sleeps again cost about 390 ms each.

A sleeping pile with a few awake grains costs more than without locking (36,000 grains: 10 ms instead of 1.6), because the groups are looked for again every tick.

## Not done yet

- **One awake grain anywhere costs the full tick.** The grid is rebuilt and all grains are linked again. Keeping locked grains in a grid that moves with their cluster would fix it.
- **Landing unlocks the whole block**, so the ticks after it cost as much as an ordinary awake pile.
- **No tearing under load.** A held cluster comes apart only where the existing wake rules wake grains. Any chain to the floor holds a whole cluster, so part of it can overhang.
- **Clusters do not rotate**, and they never form in mid-air: grains must be at rest in the world to fall asleep.
- A bump does not slow the block, so momentum is not conserved there.
- Awake grains in flight only keep pace with a block while they are in the air together (the solver does not brake a group that touches no ground). A falling group with no locked grain in it is still stopped by the solver alone, with deep overlap when it is fast.
