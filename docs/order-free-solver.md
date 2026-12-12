# Order-free solver

Code: `crates/latch_core/src/collision/order_free/`. Tests: `crates/latch_core/tests/order_free_*.rs`. Demo video: `cargo run --release -p latch_core --example order_free_two_server -- OUT.mp4` (needs `ffmpeg` with libass).

Switch it on with `ResolverConfig { order_free: true, .. }`. It is off by default, and then the resolver gives the same bits as before. Every grain needs a `scheduler::Key`.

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

## Two servers

A server runs `RegionResolver::run_with_copies(world, copies)` (through `System::run_world_with_copies`): its own bodies plus copies of the neighbour's, as of the start of the tick. It solves all of them and keeps only its own. Results are never sent.

**With `iterations` passes, the copies must reach `iterations` neighbours past the border.** The outermost copy lacks a neighbour, so it is wrong after the first pass. The error moves in one body per pass, and after the last pass it is one body short of the border.

40 cars in a queue, 20 per server, pushed by the last one, 10 passes:

| Cars copied | First tick that differs from one server |
|---|---|
| 0 to 3 | 28 (the push arrives) |
| 4 to 6 | 29 |
| 7, 8 | 35 |
| 9 | 93 |
| 10, 11, 12 | never (10,000 ticks) |

Shallow copies can look right for a while, because a push that has passed through nine cars is often smaller than one unit (10 µm) and is rounded away.

For anything but a queue, copy by distance: `RegionResolver::copy_distance(max_step)` is the distance that always suffices if no body moves farther than `max_step` in a tick. It is a worst case. A sand heap that needs 20 diameters by this rule agreed from 8 on, and a flatter one from 6 on.

## What it costs

Against the default solver; M1 Max, other jobs running (load about 10).

| | Default, 10 passes | Order-free, 10 | Order-free, 40 |
|---|---|---|---|
| Worst overlap, silo of 10 / 50 / 200 layers (worst of 3 piles) | 7 / 18 / 24% | 10 / 13 / 21% | 8 / 13 / 18% |
| Average overlap at rest, same silos | 0.1 / 0.13 / 0.2% | 0.4 / 0.6 / 0.6% | 0.1 / 0.15 / 0.15% |
| 200 layers, 95% asleep at tick | not within 1,500 | about 1,300 | about 1,300 |
| Pyramid of 10 layers, free-standing, 2,000 ticks | stands | stands | stands |
| Queue pushed at 20 m/s, worst overlap | 41% | 12% | 7% |
| Momentum 5 / 100 ticks after a hit | 103 / 12% | 100 / 100% | 100 / 100% |
| 100,000 grains awake, ms per tick | 65 | 76 | 213 |

More passes mean deeper copies: 40 passes need 40 neighbours.

Momentum is kept because a body's velocity is its displacement without the moving out of overlaps. The default solver takes the smaller of two motions, which loses speed in every chain of contacts.

## Not done yet

- **Copies are chosen by the caller.** Nothing in `latch_net` sends them yet; the tests and the demo exchange them inside one process.
- **One architecture tested.** The arithmetic should give the same bits on any IEEE 754 machine, but no test compares two kinds of CPU.
- **Not combined with locked sleeping.** A locked block moves as one body however wide it is, so it needs one owner or a copy of the whole block.
- **Sleep**: one awake grain brings back the full neighbour search. A few grains (under 1% of a deep pile) stay awake for a long time. A sleeping body hit by another does not budge until the next tick, as in the default solver.
- **Falling piles are braked** by `linear_damping` as in the default solver: 100 ticks after its floor is removed, a pile of 100,000 falls at 8% of free fall (default: 6%).
- The search for close pairs and the passes are not optimized.
