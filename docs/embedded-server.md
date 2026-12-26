# Embedded server and client

Every game runs on a server, also in single player. There is one way to write game logic, one way to interact with it and one way to render it, whatever the setup: a player alone, players on one screen, a dedicated server, or one player hosting for others (P2P). What changes between them is where the server runs and which transport connects the clients, not the game. So a single-player game can become a multiplayer one, or support both, without a second version of its rules, input or picture.

`Client::run()` (and so `Room::run()`) starts two halves: an authoritative server on its own thread, and a client in the window. Single player is one server with one client. Game code does not change.

```rust
room.run()?; // the server runs the game, the window plays on it

// The same two halves by hand, for another transport or another loop:
let (server_end, client_end) = in_process::pair();
let (authority, mut player) = client.split(server_end, client_end);
let server = Server::start(authority)?;
player.update(Instant::now(), |state| { /* every state shown */ })?;
let end = server.stop()?; // joins the thread, returns the game
```

## Who does what

| Part | Crate | Job |
|---|---|---|
| `Authority` | `latch_net::server` | The `Game`, its `Sources` and the connection. One `step`: take the inputs that arrived, run the tick, send the state. No clock, no thread |
| `Server` | `latch_net::server` | Steps an `Authority` on its own thread, with its own worker threads: the tick due is `time::tick_at(ms since start)` |
| `ServerEnd`, `ClientEnd` | `latch_net::transport` | The connection, two small traits. `in_process::pair()` is the only implementation |
| `Player` | `latch_runtime` | Devices, scene, sound and a `View`. It holds no `Game` |
| `StateFrame`, `View` | `latch_core::scheduler` | The state of one tick boundary, immutable; and a client's copy of it, which has no systems and never ticks |

## The rule

- **The server never waits.** No call of a transport may block. At most 16 states wait for a client; for a new one the oldest is dropped. A stalled window, a slow display or a closed client changes nothing on the server.
- **The clock chooses when a tick runs, never what it does.** No wall time reaches game state. A machine that falls more than 16 ticks behind lets that time go (`Finished::slipped`): game time slows down, no tick is skipped.
- **Every input carries its tick.** When the state before tick T arrives, the client samples its devices and sends the goals for T. If the window hung, ticks ran that it could not sample. They get only what is known: a key held before and still held counts as held all the time. A key that is new at the end counts from T on. A key no longer held ends with the last sample, and one pressed and released in between counts for T alone. A late goal goes through the [rollback](rollback.md) of the game: the result is the one of a goal on time. There is no second mechanism.
- **Older than 16 ticks is refused**, as are goals more than 64 ticks ahead, for a seat the server does not know or in a wrong format (`Authority::refused`). A client names a seat, never an actor; the server's sources say which actor a seat drives.
- **A tick without an input is idle.** The last goal is not repeated. This is the rule of [timelines and missing packets](architecture-layers.md#the-boundary).
- **The client shows, it does not predict.** What it shows is the state the server published, bit for bit, also when a later correction changes that tick. Sounds follow the [cue rules](rollback.md#what-a-game-sees): corrected ticks bring their events along, and an event heard once is not played again.
- **A warm server asks for no memory.** Once every list has been as long as it gets, a tick allocates nothing, with inputs on time or late (`crates/latch_net/tests/server_allocations.rs` counts it). That includes physics with either solver: a scene that is run again, with impacts, objects falling asleep and a floor that drops away, asks for nothing (`crates/latch_core/tests/collision_allocations.rs`). Entities that live for a short time need no object pool in the game: shots that are created and removed every tick use the memory of earlier ones, with two servers and after late inputs too (`crates/latch_net/tests/spawn_allocations.rs`). Memory grows again when the game is larger than ever before. Still allocating, each time it happens: a player joining or taking over another actor.
- **A warm client asks for no memory** for its devices, the goals it sends, and the picture and sound it prepares (`crates/latch_runtime/tests/client_allocations.rs`). What the view knows about parts of the level that nobody walks on any more makes room for new parts after about four seconds. A cue message made with `format_args!` instead of `format!` asks for nothing up to 64 bytes. Outside this rule: `wgpu` asks 60 to 90 times per frame, whatever the number of objects drawn; a label asks about 60 times when its text changes; and a thread of its own asks about once a second which sound device is in use.
- **The server has its own worker threads.** A tick that waits for a neighboring server takes no thread from the window. Rayon also hands work over without allocating only when it comes from one of its own threads, so the server runs on one of its workers. A game that steps itself outside a pool still allocates about once per 63 pieces of work handed over.
- **Stopping joins.** `Server::stop` and dropping a `Server` return after its thread has ended. An error or a panic of the game comes out of `stop`.

`Source`s move to the server's thread with the game, so they are `Send + Sync`: an AI closure may capture an `Arc`, not an `Rc`.

A `View` follows entities by `Key`. An entity despawned and spawned again under the same key between two states shown counts as the same one.

`Client::advance` still steps a game in the caller's loop, for tests and tools that own their clock. `replay_windowed_at(ticks, hz)` uses it, because its time is virtual.

## What it costs

`cargo run --release -p latch_core --example handover_bench` on the build machine (Windows x86-64), 8 threads, the scene of `rollback_bench` (walkers of 44 bytes, 28 written every tick), 200 ticks:

| Per tick, medians of two runs | 100,000 walkers | 1,000,000 walkers |
|---|---|---|
| `Game::step`, no client | 0.50 / 0.62 ms | 2.95 / 3.00 ms |
| `Game::step` + `publish` | 0.52 / 0.73 ms | 2.70 / 2.79 ms |
| slowest 1% of that, from | 0.94 / 0.95 ms | 3.30 / 3.56 ms |
| `View::show`, on the client's thread | 0.20 / 0.18 ms | 2.80 / 2.95 ms |
| slowest 1% of that, from | 0.47 / 0.29 ms | 3.70 / 3.84 ms |
| New bytes per state (the history keeps the same ones) | 2.7 MB | 27 MB |
| State in the client's `View` | 4.2 MB | 42 MB |
| 16 ticks of history (as before) | 44 MB | 442 MB |

So a client adds 0.02 to 0.11 ms to a server tick at 100,000 bodies. At a million the difference is smaller than the noise (from -0.2 to +0.4 ms over both thread counts).

The state published after a tick is the state the rollback history has to keep before the next one, so its buffers are shared: publishing moves that copy to an earlier moment and adds no bytes. (`publish` alone takes 0.3 to 0.9 ms; the next step is shorter by about as much.) The client pays for `show` on its own thread, and writes only columns that changed.

States waiting for a stalled client are those the history holds too, so they add no component data while both hold the same ticks. The client's `View` is the added memory: one more copy of the state.

Known ways to make it cheaper, not built: the picture could read a `StateFrame` directly instead of through a `View`; tokens per page would copy only pages written ([rollback.md](rollback.md#what-it-costs)).

## Not built

- A network transport. QUIC, deltas against the acknowledged state and their CRC are the next step of [#25](https://github.com/UnbrokenTechnology/latchengine/issues/25). `InputPacket::shown` already tells the server which state a delta can start from. Events are Rust values (`dyn Any`) and need a wire format first.
- Prediction on the client, and sending inputs ahead by the travel time. In one process an input normally arrives before its tick runs.
- More than one client per server, joining a running game, interest management.
- A tick shared between servers through the wall clock ([#35](https://github.com/UnbrokenTechnology/latchengine/issues/35)): a server counts from its own start. Servers that share a world run in step instead ([border-exchange.md](border-exchange.md)).

## Proof

- `crates/latch_net/tests/server.rs`: inputs 0 to 16 ticks late (six seeds) give the hash of inputs on time at every tick; 17 late is refused and changes nothing; over a running server the client's state equals the server's at every tick it acknowledges; quick, stalled and slow clients side by side leave the tick rate alone; stop, drop, error and panic.
- `crates/latch_net/tests/server_allocations.rs`: no allocations in a warm tick, with inputs 0, 1, 5 and 12 ticks late, and none in the whole program while a `Server` moves 50,000 bodies on all its threads.
- `crates/latch_runtime/tests/client_allocations.rs`: no allocations in a warm client with twelve other walkers, a door that slides, pickups, jumps and a score, when it updates every tick, every third and every ninth.
- `crates/latch_runtime/tests/embedded_server.rs`: keys go in at a `Player`, through a transport that delays each packet; same game, no sound twice; same game as `Client::advance`; a window at 8 Hz.
- `crates/latch_core/tests/view.rs`: a `View` against a game that spawns and despawns every tick, with frames lost and ticks run again.
- `latch --verify`: a real window on the server thread shows the 1,000 tick hashes of the headless run.
