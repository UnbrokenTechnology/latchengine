# System scheduler

Code: `crates/latch_core/src/scheduler/`. Tests: `crates/latch_core/tests/schedule_*.rs`.
Benchmark: `cargo run --release -p latch_core --example schedule_bench`.

## The contract

A tick is a function of the state at the start of the tick and that tick's inputs. Nothing else reaches it: no wall clock, no global randomness, no thread count, no archetype or row order, no entity slots, no question of which server holds which entity. So a server can save a tick's state, run on, restore it and re-run with the same inputs, and get the same bits (rollback, re-simulation, replay), and several servers that each own part of the world get the same result as one server.

## Five concepts

```rust
use latch_core::scheduler::{Key, Schedule, Simulation, System, TickInputs};

let schedule = Schedule::build(vec![
    System::new("steer").reads::<Thrust>().writes::<Vel>().each(|c| {
        let (thrust, vel) = (c.read::<Thrust>()?, c.write::<Vel>()?);
        for (v, t) in vel.iter_mut().zip(thrust) { v.x += t.x; v.y += t.y; }
        Ok(())
    }),
    System::new("move").reads::<Vel>().writes::<Pos>().each(|c| { /* ... */ Ok(()) }),
])?;                                     // errors here, not at run time

let mut sim = Simulation::new(schedule, seed);
sim.spawn(Key(1), EntityBuilder::new().with(Pos::default()).with(Vel::default()))?;
let mut inputs = TickInputs::new();
inputs.set(Key(1), Thrust { x: 1, y: 0 });
sim.tick(&inputs)?;
```

- **`Key`**: an entity's stable identity, a `u64` component every simulated entity has. `Entity` stays the local handle (slot + generation); systems, snapshots, hashes and hand-overs use the key. A system spawns with `Key::derive(parent, tick, n)`, so the key does not depend on which server spawned it.
- **`System`**: a name, its access, its code. `reads::<T>()` and `writes::<T>()` are about its own rows: it runs over every owned entity that has all of them. A write view starts as the current value. `looks_up::<T>()` reads `T` on other entities by key. Code is either `each(|chunk| ..)`, called once per tile of rows (at most one page, sized to L1, in parallel), or `run_world(|world, info| ..)` for whole-world code such as the collision resolver (`run_world_with_copies(|world, copies, info| ..)` if it also reads border copies; it must declare what it reads from them with `looks_up`).
- **`Chunk`**: what `each` gets: `keys()`, `read::<T>()`, `write::<T>()`, `lookup::<T>(key)`, `info()` (tick, seed, `random(key, salt)`), `spawn`, `despawn`. Views are typed slices fetched once per tile; the row loop is plain slice code.
- **`Schedule`**: the systems in order. **The result is the same as running them one after another in that order**, each seeing what the earlier ones wrote. The schedule groups them into stages that run in parallel: a system that reads or writes what an earlier one writes goes to a later stage; one that writes what an earlier one reads may share its stage (it writes the next buffer, readers see the current one). Each stage ends by swapping exactly the columns written in it.
- **`Simulation`**: one server's owned entities, its read-only border copies (`set_ghosts`) and the schedule. Between ticks the network layer uses `save`/`restore` (`Snapshot`), `take`/`insert` (hand-over, `EntityRecord`), `set_ghosts`, and `state_hash` (sum over entities, so per-server hashes add up to the whole world's).

## Rules (checked by `Schedule::build` unless noted)

1. Unique names, at least one read or write, no write to `Key`.
2. A component looked up on other entities must not be written earlier in the tick. Border copies only have the state at the start of the tick, so such a read would differ between one server and several. Put the reader first (it reads last tick's value) or read only your own rows.
3. Undeclared access fails the tick (`AccessError`), not silently.
4. Spawns and despawns are applied at the end of the tick, sorted by key.
5. Not checkable, so by contract: `each` code depends only on its chunk (it is `Fn`; no statics, atomics or interior mutability), uses no float maths that differ between platforms, and components have no padding bytes (the hash and snapshots see every byte). `run_world` code reads the current buffer of its declared components, writes the next buffer of its declared writes, never swaps buffers, spawns or despawns, and keeps only scratch state.

## Servers and relations

A system can write only entities its simulation owns: write views cover owned rows only, and border copies live in a separate world that is only read. A relation is an entity of its own (for example `Link { a, b }`); `relation_owner(a, owner_a, b, owner_b)` gives it to the owner of the endpoint with the smaller key, which both sides compute alone. The owner updates the relation; the endpoints' servers read it as a border copy. A relation without state of its own, such as two bodies touching, needs no owner: every server that cares solves it and gets the same bits (`docs/order-free-solver.md`). Inputs are applied to border copies too, so both sides start the tick from the same state. `tests/schedule_two_servers.rs` shows the whole exchange: after each tick, hand over what changed owner, then send each server border copies of what its systems will look up.

## Collision order

The default solver puts every grain with the selected position and velocity components in one grid. Adding a colour or team leaves contacts, sleep and waking unchanged. The solver checks identities each tick and reuses the mapping from solver rows to storage rows until the identities or layouts change.

Within a region, ties go by the rank of each grain's `Key` among the world's grains. Switching to this order can change trajectories in existing saves. With the same keys and solver version, shuffling rows and restoring a snapshot give the same result (see `tests/schedule_collision.rs`). A bare `World` can omit keys or repeat them. Entity IDs then decide ties, so spawn order can still matter.

Different servers can have different sets of grains and region boundaries. Use [the order-free solver](order-free-solver.md) for shared borders.

## Not done yet

- Spawns from outside the tick (`Simulation::spawn`, a player joining) are not inputs: the network layer must log them with the inputs to replay them.
- Lookups go through a hash map per call (about 50-100 ns); fine for relations, not for spatial queries over many neighbours.
- `World::register_system` and `SystemDescriptor` are the older, unchecked registry and are not used by the scheduler.
