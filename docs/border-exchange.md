# Border exchange: several servers, one world

The world is split into cells of 192 m. Each cell has one authoritative server. Together the servers compute, bit for bit, the game one server would: bodies collide across a border, walk over it and rest on it, and a late input takes all servers back together. They run in one process, one thread each.

```rust
let owners = AuthorityMap::two_cells(NodeId(0), NodeId(1));   // or any function of the cell
let territory = Territory::new(owners, margin);               // the same on every server
let (to_b, to_a) = in_process::peers();                       // `mesh` for more than two

game.join(BorderExchange::new(NodeId(0), territory, [(NodeId(1), to_b)]));
let server = Server::start(Authority::new(game, sources, seats, link))?;  // as with one server
```

Nothing else changes: `Game::step`, `Sources`, `Authority` and `Server` work as before.

## Who does what

| Part | Crate | Job |
|---|---|---|
| `CellGrid`, `CellId` | `latch_net::cell` | Which cell a position is in, in whole numbers. Squares on x and z, any height |
| `AuthorityMap` | `latch_net::authority` | Which server owns a cell: **one function**. Hilbert ranges will replace it and nothing else |
| `Territory` | `latch_net::territory` | Who owns an entity, and who needs a copy of it |
| `BorderExchange` | `latch_net::exchange` | The protocol, for any number of servers |
| `PeerEnd` | `latch_net::transport` | The connection between two servers. `in_process::peers()` is the only implementation |
| `Neighbors` | `latch_core::scheduler` | The seam: what `Game` asks of the other servers before each tick |
| `EntityBatch` | `latch_core::scheduler` | Many entities as whole columns |

## The rule

- **An entity belongs to the server of the cell its center is in**, decided at each tick boundary from its position. A position exactly on a border belongs to the cell with the larger number.
- **A server gets a copy of everything within `margin` of any of its cells.** It owns nothing outside its cells, so it has everything within the margin of everything it owns. The copies are the scheduler's border copies: a second world, read only, sent anew every tick.
- **Hand-over: snapshot, transfer, resume, inside one boundary.** The old owner copies the entity, removes it and sends it. The new owner has it before the tick starts. So in every tick each entity has exactly one owner. The old owner also works out who needs copies (itself included), so one round of packets is enough.
- **Servers run in step.** A server waits for the packets of the others before it runs a tick. It still never waits for a client.
- **A late input takes all servers back.** Before each new tick every server tells the others the inputs it was given and the oldest tick it must run again. All take the earliest, go back and run forward with the usual exchange. An input may therefore be given to any server, also one that does not own the entity. If two servers give different values for the same component and tick, that of the entity's owner in that tick counts, everywhere. If neither owns it, that of the larger `NodeId` counts.
- **What sources answer is shared too.** A server asks its sources for the entities it owns, then sends the answers for entities others hold copies of. Both sides start the tick from the same state. What a server samples for an entity it does not own does not count.

Per tick each server sends every other one: one proposal (new ticks only), one border packet, one input packet.

## The margin

The margin is how far the systems of a game look from an entity, at the start of a tick. Too small a margin gives another result than one server. It must cover two things:

**Queries.** A game states once how far its systems look at most and how wide its widest body is. The engine works out the margin: a body is copied by its center, so it is `look` plus half a body.

```rust
define_world_limits!(pub Orchard { look: 80 METERS, widest_body: 4 METERS });
define_range!(pub Sight, 75 METERS in Orchard);        // each kind of looking

let schedule = Schedule::build(systems)?.with_limits::<Orchard>();
let territory = Territory::new(owners, Orchard::MARGIN);
```

A game that states nothing has `StandardLimits`: 60 m and 10 m. More distance means more copies, so state as little as the game needs. Level boxes count with their whole extent: a floor over many cells is copied to every server near any part of it.

| Mistake | Found |
|---|---|
| A range longer than `look`; a fixed distance longer than its range | does not compile |
| A distance from game data longer than its range | shortened to the range |
| A server whose margin is too small for the limits | its first step is refused |
| Spawning a body that is too wide | refused with an error |
| A range of other limits than the schedule has; a body that grows too wide later | panics in debug builds |

The limits hold on one server too, so a game that later runs on several needs no change. They do not apply to a game that states none and has no system with [query views](query_accelerator_design.md#0-what-is-built).

**Colliding bodies.** The margin must also be at least `RegionResolver::copy_distance(widest, fastest step)`, which needs the [order-free solver](order-free-solver.md#two-servers). Nothing checks this. For `Game::new()` characters touch only level boxes, so a few meters are enough.

## What is refused

These stop the step with an error instead of giving a wrong result: an entity with no component that says where it is (`Territory::placed_by` adds one), a cell whose owner is not among the servers, servers with another cell size, margin, seed or tick, a margin too small for the limits of the game, packets out of turn, and a server that says nothing for 5 s (`with_patience`). `Game::advance` is refused: a game with neighbors is stepped.

A server that ends ends the others: their `step` returns `NeighborGone`, and `Server::stop` returns the game with `neighbor_gone` set. Taking over its cells is a later part of [#27](https://github.com/UnbrokenTechnology/latchengine/issues/27).

## What it costs

`cargo run --release -p latch_net --example border_bench` on the build machine (Windows x86-64, 16 threads). The bodies are those of the whole world, half on each server, evenly spread over two cells; both servers run at the same time with 8 threads each. 52 bytes per body, no collisions. "Near the border" is the share of a server's own bodies that the other one gets copies of. Medians of 80 ticks on one server, two runs, waiting for the other server left out:

| Bodies | Near the border | Server's step | Of it the exchange | Copies held | Sent per tick | Step after an input 16 ticks late |
|---|---|---|---|---|---|---|
| 100,000 | one server | 0.33 / 0.29 ms | | | | 13.5 / 12.1 ms |
| | 1% | 0.50 / 0.52 ms | 0.11 / 0.11 ms | 497 | 0.02 MB | 11.6 / 13.3 ms |
| | 5% | 0.65 / 0.67 ms | 0.26 / 0.29 ms | 2,496 | 0.12 MB | 14.9 / 17.1 ms |
| | 20% | 0.98 / 0.95 ms | 0.60 / 0.57 ms | 10,001 | 0.50 MB | 20.9 / 22.0 ms |
| 1,000,000 | one server | 3.71 / 3.16 ms | | | | 149 / 142 ms |
| | 1% | 5.03 / 4.11 ms | 0.82 / 0.76 ms | 4,997 | 0.25 MB | 125 / 116 ms |
| | 5% | 7.10 / 6.11 ms | 2.81 / 2.64 ms | 25,002 | 1.24 MB | 166 / 147 ms |
| | 20% | 13.5 / 13.3 ms | 9.08 / 9.24 ms | 100,013 | 4.96 MB | 286 / 277 ms |

About 5 (at 100,000) and 52 (at a million) bodies per tick leave each server. Beyond a fixed part for looking through all bodies, the cost follows the copies, about 0.1 microseconds each at a million bodies. Here two servers on one machine are slower than one, because they share its threads and memory; a second machine was not measured.

**Memory is asked for once.** The copies fill the same world every tick. The memory of a packet that came in carries the next one that goes out, so it goes back and forth between two servers. Once warm, a whole tick asks for none, the exchange and its inputs included, also when entities change server or an input comes late; `tests/border_allocations.rs` accepts only zero. Compared side by side on a busier machine, this made the exchange about 15% to 40% shorter than building everything anew, which the table above still measured (a million bodies, 20% near the border: 13.7 ms before, 9.6 ms after).

A known way to make it cheaper, not built: send only the components that systems look up.

## Planned: globally visible entities

Decided, not built ([#111](https://github.com/UnbrokenTechnology/latchengine/issues/111)). A flag on an entity gives every server a copy of it every tick, at any distance. It is for the rare entity that something far away depends on, such as the detonator of a remote-controlled bomb. Set it very rarely: the cost is flagged entities times servers.

The thing that reacts watches the thing that acts. The detonator changes only itself; the bomb holds the detonator's `Key`, looks it up and explodes. So only the owner changes an entity, and nobody has to find out who owns the bomb.

## Not built

- **Remote views**, such as a screen that shows what a far camera sees ([#113](https://github.com/UnbrokenTechnology/latchengine/issues/113)).
- **Links between bodies** (`DistanceLink`, any relation entity). They have no place, so they are refused. The rule is known (a linked group is copied whole, [order-free solver](order-free-solver.md#two-servers)), but finding a group that lies on several servers takes more than one round of packets.
- **Sources and clients that follow their actor.** After a hand-over the new owner has no source for it and the seat of the old one is retired, so the actor stands still unless it gets inputs by key. An AI sees only what its own server owns. A client is shown only its own server's entities.
- **Pickups across a border**: collector and item must be on one server ([architecture-layers.md](architecture-layers.md#facts-and-responses)).
- Separate processes, a wire format for `EntityBatch`, discovery, Hilbert ranges, failover, combat bubbles, a tick shared through the wall clock.
- Running ahead without waiting. A server could guess the copies and run again when they differ; in one process there is nothing to gain.
- Hysteresis at the border. A body that trembles on it is handed over each time; that costs one record and changes no result.

## Proof

- `crates/latch_net/tests/border_exchange.rs`: per tick, the servers' hashes add up to one server's and every entity has exactly one owner. A body that crosses at least 11 times; a collision across the border; 900 grains that come to rest on it; a late input that undoes a hand-over or makes one in the past, given to either server; 240 grains shoved about over 5 seeds, 0 to 16 ticks late, at either server; four servers at a corner; three servers with scattered cells narrower than the margin; spawns and despawns every tick. With copies that reach too little the same comparisons fail, as they must.
- `crates/latch_net/tests/border_allocations.rs`: no allocations in a warm tick of two servers, with hand-overs, a changing number of copies and late inputs.
- `crates/latch_net/tests/exchange_refusals.rs`: every refusal above; 16 ticks late counts and 17 does not, on both servers alike.
- `crates/latch_net/tests/two_servers.rs`: two running `Server`s with a client each, walkers of the default game over a shared floor; a source on one server that an entity on the other reads; stopping either server.
