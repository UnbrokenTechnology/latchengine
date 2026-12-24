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
- **`System`**: a name, its access, its code. `reads::<T>()` and `writes::<T>()` are about its own rows: it runs over every owned entity that has all of them. A write view starts as the current value. `looks_up::<T>()` reads `T` on other entities by key. `rolls::<S>()` rolls random stream `S` ([same-bits.md](same-bits.md)). Code is either `each(|chunk| ..)`, called once per tile of rows (at most one page, sized to L1, in parallel), or `run_world(|world, info| ..)` for whole-world code such as the collision resolver (`run_world_with_copies(|world, copies, info| ..)` if it also reads border copies; it must declare what it reads from them with `looks_up`).
- **`Chunk`**: what `each` gets: `keys()`, `read::<T>()`, `write::<T>()`, `lookup::<T>(key)`, `rolls::<S>()` (random numbers), `info()` (tick, seed), `spawn`, `despawn`. Views are typed slices fetched once per tile; the row loop is plain slice code.
- **Query views**: `queries::<T, V>()` on a system and `chunk.query::<T, V>()` give this tick's index over a component: what is near, what a ray hits, who has a value. See [query_accelerator_design.md](query_accelerator_design.md#0-what-is-built).
- **`Schedule`**: the systems in order. **The result is the same as running them one after another in that order**, each seeing what the earlier ones wrote. The schedule groups them into stages that run in parallel: a system that reads or writes what an earlier one writes goes to a later stage; one that writes what an earlier one reads may share its stage (it writes the next buffer, readers see the current one). Each stage ends by swapping exactly the columns written in it.
- **`Simulation`**: one server's owned entities, its read-only border copies (`set_ghosts`) and the schedule. Between ticks the network layer uses `save`/`restore` (`Snapshot`), `take`/`insert` (hand-over, `EntityRecord`), `set_ghosts`, and `state_hash` (sum over entities, so per-server hashes add up to the whole world's).

## Rules (checked by `Schedule::build` unless noted)

1. Unique names, at least one read or write, no write to `Key`. Every random stream has its own number and belongs to one system.
2. A component looked up on other entities must not be written earlier in the tick. Border copies only have the state at the start of the tick, so such a read would differ between one server and several. Put the reader first (it reads last tick's value) or read only your own rows. A query counts as a lookup of everything its view is built from.
3. Undeclared access fails the tick (`AccessError`), not silently.
4. Spawns and despawns are applied at the end of the tick, sorted by key.
5. Not checkable, so by contract: `each` code depends only on its chunk (it is `Fn`; no statics, atomics or interior mutability), uses no float maths that differ between platforms ([same-bits.md](same-bits.md)), and components have no padding bytes (the hash and snapshots see every byte). `run_world` code reads the current buffer of its declared components, writes the next buffer of its declared writes, never swaps buffers, spawns or despawns, and keeps only scratch state.

## When a component changes

Component bytes from outside the process (a save file, a script, a packet) are checked against the registered layout before any state changes. List a component's fields to allow them: `define_component!(Mover { vel, frac, spare }, "my_room.Mover")`. The compiler refuses a forgotten field, padding and types with invalid bit patterns. Without the list a component still works for rollback and hand-overs, but `Snapshot::to_bytes`, `TickInputs::set_raw` and `EntityBuilder::with_raw_bytes` return `LayoutError::FieldsNotDeclared`.

`Snapshot::to_bytes` stores a hash of each component's name, size, alignment and fields (name, offset, size). A component that gains, loses, moves or renames a field gets another hash, so `Snapshot::from_bytes` refuses older saves with `LayoutError::LayoutChanged` (`WrongSize` if the size changed too). Nothing is guessed or filled in. Either let old saves go, or carry them over:

1. Give the new layout a new name, such as `"my_room.Mover.2"`, and a new id if you set ids yourself. Name every gap as a field (`spare: u8`, always 0).
2. Keep the old struct in the loader under its old name.
3. Before `from_bytes`, use both types' `id()` once, so that they are registered.
4. Restore into a `Simulation`, then for each key `take` the record, replace the old component by the new one with a chosen value for the new field, and `insert` it. `an_old_save_is_carried_over_when_a_component_gains_a_field` in `crates/latch_core/tests/raw_layout_boundaries.rs` is the whole loop.

All servers and clients of one world must run the same layouts: a hand-over or border copy carries component ids and bytes but no hash, so only its sizes are checked. Two limits remain: the hash does not see a field's type (`i32` to `u32` or `f32`), nor a change of meaning, such as another unit. Give the component a new name for those.

## Rollback

`Game` keeps the state before each of the last 16 ticks and the inputs of each, and runs again from the tick of an intent that comes late. `History` is the part a host of several servers uses directly. See [rollback.md](rollback.md) for the rule, the proof and the costs.

## Servers and relations

A system can write only entities its simulation owns: write views cover owned rows only, and border copies live in a separate world that is only read. A relation is an entity of its own (for example `Link { a, b }`); `relation_owner(a, owner_a, b, owner_b)` gives it to the owner of the endpoint with the smaller key, which both sides compute alone. The owner updates the relation; the endpoints' servers read it as a border copy. A relation without state of its own, such as two bodies touching, needs no owner: every server that cares solves it and gets the same bits (`docs/order-free-solver.md`). Inputs are applied to border copies too, so both sides start the tick from the same state. `tests/schedule_two_servers.rs` shows the whole exchange: after each tick, hand over what changed owner, then send each server border copies of what its systems will look up. The engine makes this exchange for entities with a place ([border-exchange.md](border-exchange.md)), not yet for relations.

## Collision order

The default solver puts every grain with the selected position and velocity components in one grid. Adding a colour or team leaves contacts, sleep and waking unchanged. The solver checks identities each tick and reuses the mapping from solver rows to storage rows until the identities or layouts change.

Within a region, ties go by the rank of each grain's `Key` among the world's grains. Switching to this order can change trajectories in existing saves. With the same keys and solver version, shuffling rows and restoring a snapshot give the same result (see `tests/schedule_collision.rs`). A bare `World` can omit keys or repeat them. Entity IDs then decide ties, so spawn order can still matter.

Different servers can have different sets of grains and region boundaries. Use [the order-free solver](order-free-solver.md) for shared borders.

## Not done yet

- Spawns from outside the tick are logged and replayed by `Game::spawn` ([rollback.md](rollback.md)). A bare `Simulation::spawn` is not an input: who calls it must log it with the inputs to replay it.
- Lookups go through a hash map per call (about 50-100 ns); fine for relations, not for spatial queries over many neighbours. Use a query view for those.
- `World::register_system` and `SystemDescriptor` are the older, unchecked registry and are not used by the scheduler.
