# ECS double buffering

Every component column has two buffers. Systems read one and write the other, so the order in which entities are processed, and the number of threads, cannot change the result.

## Why

With a single buffer, an entity that reads its neighbour sees the old or the new value depending on which of the two was processed first:

```text
A first: A reads B (old), writes A; B reads A (new), writes B
B first: B reads A (old), writes B; A reads B (new), writes A
```

The two orders give different results. With two buffers both read the old values, in any order.

## Rules

- **Current** (`cur`) is read, **next** (`nxt`) is written. `ComponentColumn` keeps a list of pages for each; rows are added and removed in both together.
- A system's write view starts as the current value, so it may write only some of the rows or fields.
- One system writes a component per stage. Systems in one stage all read the state from the start of the stage.
- At the end of each stage the scheduler swaps the buffers of the (archetype, component) pairs written in it, and no others. A later stage therefore reads what an earlier one wrote.
- Between ticks only the current buffer holds state; the next buffer is scratch. Snapshots and hand-overs copy the current buffer alone.

The scheduler does the swapping; systems never swap buffers. See [system-scheduler.md](system-scheduler.md).

## Iterative solving

Two buffers give one read state and one write state per stage. A solver that runs several passes needs more: each pass has to see an earlier one. The region resolver copies what it needs into scratch buffers, runs its passes there and writes the next buffer once. The general rule for resolvers is open; see [design-status.md](design-status.md#how-resolvers-read-and-write-open).

## Cost

- **Memory**: twice the component data. Entity ids are not doubled, and assets are not in the ECS.
- **Copying**: the scheduler copies each tile's written columns from current to next before the system runs, so that the write view starts as the current value.
- **Swapping**: exchanges the two page lists of a column; no component data is copied.
