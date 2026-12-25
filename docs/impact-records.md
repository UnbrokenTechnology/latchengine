# Impact records, switched on by need

Status: **planned, not built.** This page keeps the idea, what was measured, and where the working prototype is.

## The problem

The order-free solver estimates a strike over at most `ResolverConfig::impact_reach` bodies (16) and starts anew every tick. In a row of light bodies longer than that between two very heavy ones, a slow push mostly stalls: the far end does not know that a truck stands behind the light body touching it (issue #63).

An **impact record** is what a body remembers of a push from one tick to the next: the mass behind it, the mass ahead of it, and momentum that is on its way to bodies the estimate did not reach. With records the push goes on where the last tick's estimate ended.

Rows of 32 to 63 light bodies between two that are 1,000 times heavier, 1,000 ticks, middle of the 32 lengths:

| | Without records | With records |
|---|---:|---:|
| Slow push (300 units per tick): speed of the far end, of the ideal | 19% | 99.7% |
| Fast hit (3,000): the same | 99% | 88% |

A body faster than the contact margin per tick gets no record, so records are not meant to help fast hits.

## Why not always on

In the prototype every estimate with unequal masses writes records, needed or not. That costs 32 bytes per body, for bodies that never use them too, and time: a pile of 20,000 mixed bodies took about 66 ms per tick with records and 51 ms without (a rough figure from a busy machine).

## The trigger

The engine decides, not the game: no developer should have to know what an impact record is. The solver can tell when one is needed. The search in `order_free/impact.rs` (`seed`) goes outward from a strike in steps and stops after `impact_reach` of them. **Records are needed only if it stopped there with bodies still in front of it.**

Counted with the prototype:

| Scene | Estimates | Stopped by the reach |
|---|---:|---:|
| Pile of 20,000 mixed bodies, 150 ticks | about 297,000 | 0 |
| Row of 12 light bodies | 1 | 0 |
| Row of 48 light bodies | 12 | 7 |

So the pile would write no records at all, and a long row would get them in the tick it is struck. The condition, as it was counted:

```rust
// After the search, for the estimate `k` with its members in `group`:
let cut_off = group.iter().any(|&i| {
    layer[i] == impact_reach
        && relations.of(i).iter().any(|&j| {
            let j = j as usize;
            owner[j] == usize::MAX && !bodies[j].immovable
        })
});
// An estimate that takes over a push must carry it on, even if it reaches
// the end of the row itself.
let takes_over = group.iter().any(|&i| marks[i].held != [0; 3]);
let records = calm && (cut_off || takes_over);
```

It reads only bodies near the strike, so it can be the same on every server that solves the row. The body it looks at beyond the last step has to be inside the copy distance (`copy_hops`).

To be shown when it is built: that rows still get the 99.7% above with records written only on this condition, that the pile costs the same as without records, and that two servers agree while a record starts, travels and ends.

## Where to keep them

This is the larger part of the work. Records are state: they must be saved for rollback, count in the state hash and go along in border copies and hand-overs. An entity's components are fixed when it is spawned, so a component for records would have to be on every body.

The plan is a table owned by the engine that holds records only for the bodies that have one, sorted by `Key`:

```rust
/// Part of the simulation's state, beside the entities. Usually empty.
struct ImpactRecords {
    rows: Vec<(Key, ImpactRecord)>, // sorted by key
}
```

- Rollback history saves and restores it with the tick. Empty, it costs nothing.
- `state_hash` covers it, in key order.
- Border copies and hand-overs carry the row of every body they carry.
- Games neither store it nor see it. The prototype has them store it next to the velocity, which this replaces.

## The prototype

- Pull request #93, branch `karen/63-impact-record`: complete, with tests (`order_free_push_bound.rs`) and the rules that keep a held push from making momentum or energy. It is written for a solver that works in whole numbers, which `main` does not.
- Commit `4e1ff861fff15a3010aaf9f0852894605781300a`: the same for the floating-point solver, from before pairs were visited once per pass. The figures on this page come from it. Records themselves are whole numbers in both.
- Start with `order_free/record.rs` (what a record holds and when it is dropped), then `seed` and `solve_group` in `order_free/impact.rs` (who writes and hands on), then `seen` in `record.rs` (what the passes read).

One question is open in the prototype: a row wedged against an immovable body can hold more momentum than its test allows (`a_row_wedged_against_an_immovable_body_does_not_wind_up`).
