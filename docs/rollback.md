# Rollback

A game built on `Game` (and so on `Client` and `Room`) has rollback without code for it. The game keeps the last 16 ticks (256 ms at the 16 ms tick). An intent stamped with one of those ticks is put where it belongs, and the game runs again from that tick to the present before its next step. The result is, bit for bit, the game in which the intent came on time.

```rust
game.input_at(tick, key, Locomotion::walking(127, 0))?; // any tick of the last 16, or a later one
remote.receive(tick, &packet)?;                         // the same, for a `Remote` source
client.advance(elapsed, |tick, state| { /* called again for ticks run again */ })?;
```

The inputs of a window's player take the same way to the [embedded server](embedded-server.md).

Nothing else is needed. There is no switch to turn it off and no setting.

## The rule

- State is a function of the log. For each of the last 16 ticks the game holds the state before the tick, the inputs of the tick and the entities added before it from outside (`Game::spawn`). A tick computes the same bits whenever it runs ([system-scheduler.md](system-scheduler.md)), so running the log again from any tick held gives the state of a game that had the whole log from the start.
- An intent for a tick held (`next_tick() - 16` or later) is added to the log. The game notes the earliest such tick and, at its next `step` or `advance`, goes back to it once and runs to the present. Several late intents in one frame cost one run. `advance` does this even when no new tick is due.
- **An intent older than the window is refused**: `input_at` and `inputs_at` return `PastTick`, `Rollbacks::refused` counts it, and nothing changes. `Remote::receive` ignores such a packet. It is not moved to the oldest tick held. Moving it would put it after its sender's own later intents (a stale "walk left" landing on top of the "stop" that followed it), and the state would no longer be the one "as if on time", so two machines that got the same intents at different times could end differently. Refused, every intent that counts is at the tick it was stamped with, a machine can tell its sender so, and nobody can stamp an intent into the past beyond 256 ms. This is not a setting: no game needs the other rule, and a choice here is a way to break rollback by accident.
- What comes out of a tick run again is the same as far as the inputs are the same, by construction: spawns and despawns are commands of systems with keys derived from the spawner, tick and index (`Key::derive`), and an event's identity is its tick, entity, kind and number. So an entity spawned in a tick run again has the same key, and its event the same identity.

`Game::rollbacks()` gives the count, the ticks run again, the deepest run and the refused intents; `Timing` includes the time of ticks run again in the step that ran them.

## What a game sees

| Thing | In ticks run again |
|---|---|
| `Game::input`, `input_at`, `inputs_at` | Kept per tick, applied again |
| `Game::spawn` between ticks | Logged with the tick, added again at the same tick |
| Device sources (keyboard, pad: `Source::live() == true`) | The answer given the first time is kept and used again; the device is not asked about the past |
| AI, `Timeline`, `Recording`, `Remote` (`live() == false`) | Asked again with the state of the run, so an AI reacts to the corrected world |
| `possess`, `possess_at`, `release`, `record`, `forget` between ticks | Applied again at the same tick; the brain of an actor that died is kept 16 more ticks |
| The hook of `advance` / `step_observed` | Called again for each tick run again, in order |
| Cues (sound, notices) | An event heard once is not played again; one that appears in a run plays if it is at most 8 ticks old; one that moved by at most 8 ticks counts as heard |
| `Game::restore` and `Sources::restore` by hand | Start a new window: the 16 ticks before are forgotten |
| Schedule rules, `lock_axis` | Not part of the history: change them only at a restore |

A sound played for something that then did not happen cannot be taken back.

A custom `Source` must say whether it is `live()`. Return `true` only when the answer comes from outside the simulation and cannot be asked again.

## Several servers

Each server keeps its own `scheduler::History` (`record` before each tick, after the hand-overs of that tick boundary). Every server gets the same intents. For a late one, all go back to its tick with `History::rewind`, send the border copies again (going back clears them) and run forward in step, with the usual exchange after each tick. The engine does this when a game has joined others with `Game::join` ([border-exchange.md](border-exchange.md)); `tests/rollback_two_servers.rs` does it by hand.

## What it costs

Measured with `cargo run --release -p latch_core --example rollback_bench` on the build machine (Windows x86-64), 8 threads, the scene of `schedule_bench`: walkers of 44 bytes of which the systems write 28 every tick. Three ways to keep a tick were compared:

| Per tick kept | 100,000 walkers (4.4 MB) | 1,000,000 walkers (44 MB) |
|---|---|---|
| The tick itself | 0.14 ms | 1.66 ms |
| `Simulation::save()` each tick | 0.67 ms, 4.4 MB | 10.2 ms, 44 MB |
| Copy every column into reused buffers | 0.39 ms, 4.4 MB | 1.80 ms, 44 MB |
| **Share unwritten columns, copy the rest (chosen)** | **0.22 ms, 2.8 MB** | **1.05 ms, 28 MB** |
| 16 ticks held, chosen scheme | 44 MB | 443 MB |

The chosen scheme uses the token each column already has for "not written since": a column that still shows the token of the last frame is shared with it, at no cost in time or bytes. Fresh buffers are what makes `save()` slow (the allocator hands back new pages each tick); the frame that leaves the window gives its buffers to the next one. Columns of 1 MiB or more are copied page by page on the worker threads. In a debug build every shared column is compared with the live one.

**Memory is asked for once.** Going back empties the world in place and fills it again: its pages, its list of entities and its key index stay. The kept states use the buffers of states that are gone, and a state handed to a client gives its memory back when the client lets go of it. Once the window is full, keeping a tick and going back ask for no memory; it grows only when the world gets bigger than it was before. `tests/tick_allocations.rs` counts this and accepts only zero.

With 100 walkers a frame is 2.8 kB and takes 0.001 ms.

The worst case, an intent for the oldest tick held (go back, 16 ticks again, then the new tick), in one `Game::step`:

| Walkers | Step, intents on time | Step, intent 16 ticks late | Of which going back |
|---|---|---|---|
| 100 | 0.002 ms | 0.03 to 0.06 ms | 0.01 to 0.02 ms |
| 100,000 | 0.43 to 0.61 ms | 10 to 15 ms | 3 to 5 ms |
| 1,000,000 | 2.2 to 5.2 ms | 74 to 156 ms | 37 to 65 ms |

The machine was also doing other work, hence the ranges: the lower ends are the better guide.

So the worst case fits in one 16 ms tick up to about 100,000 bodies of this kind. Above that it shows as one long frame; 16 ticks of the tick alone are already 27 ms at a million.

Known ways to make it cheaper, not built:

- Going back fills the list of entities and the key index again, entity by entity, as a restore does. Writing only the columns when no entity came or went would cost about one frame copy (by the copy measured above, about 1 ms at a million walkers; an estimate, not measured).
- A system that writes a few rows of a column makes the whole column a copy. Tokens per page would copy only the pages written.
- The scheduler could hand the buffer it is about to overwrite to the history instead of copying it.

## Proof

- `crates/latch_core/tests/rollback.rs`: five seeds of random intents, each 0 to 16 ticks late, on the logic game (bullets spawned and despawned every tick, a newcomer added between ticks, events). Hash, keys alive and events of every tick equal those of the run on time, both 16 ticks after each tick and at the end. Also: exactly 16 late is accepted, 17 is refused and changes nothing; several late intents cost one run; a late intent does change what follows; border copies of the tick that was left are gone.
- `crates/latch_core/tests/rollback_two_servers.rs`: three seeds, two servers with different page sizes, late intents for walkers at the border; hand-overs and tethers across the border happen inside the ticks run again. The sum of the two hashes equals one server on time at every tick, and the state entity by entity at the end.
- `crates/latch_runtime/tests/rollback.rs`: a `Client` with a keyboard player, a remote player and an AI that chases it; packets 0 to 16 ticks late (six seeds) give the hashes of packets on time, possession changes inside the window included; each sound plays once.
