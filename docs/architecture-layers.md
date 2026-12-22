# Who decides what happens in a tick?

[Architecture](architecture.md) is the target for authority and deployment. Today the runtime runs the authoritative server on a thread of its own and plays on it as a client in the same process ([embedded-server.md](embedded-server.md)); there is no network transport yet. The diagram below shows Rust dependencies, not message flow. Follow the [principles](principles.md) when adding a default.

```
game or demo → runtime (desktop client, local bindings, Room)
                     → audio (device and mixer)
                     → render (read-only view) → core
                     → net (sources, wire format, server, transport) → core
headless game        → net, core (clock, tick inputs, ECS, schedule, character, level)
```

Higher layers can use lower public parts directly. Render and net are peers. Neither owns the simulation clock. Services holds only interfaces to external services (achievements, saves); no other crate needs it yet. Core can depend on foundational math, storage, metrics and environment support. No platform, renderer or runtime dependencies in the simulation or intent path. Camera orbit is local. A client resolves movement to world space before transmission.

## The boundary

A **typed intent component** holds one actor's goal for one tick. We use the existing sorted tick inputs, snapshots and component IDs. One locomotion value packs two signed directions and jump into three bytes before actor and tick framing. A game adds a plain component for a separate verb. Systems read columns in batches. This costs one input write per driven actor per tick, including idle actors. Measure 10,000 actors before changing storage.

A **queue of commands** fits several ordered casts in a tick. It also needs ordering across senders, duplicate handling, queue snapshot rules and a reduction to current movement. A closed command enum puts games back in the engine. Prefer an explicit bounded list as a game's typed intent if order really matters.

Sources read the same pre-tick state. One source owns each (actor, intent type). Possession replaces it at the next boundary, including scheduled changes during catch-up. Scheduled changes apply after immediate ones. The last assignment for that tick wins. Unassigned walkers start idle. Release, timeline gaps and missing packets mean neutral, never repeat last tick. An explicit queued component overrides the source for that tick. Record resolved values, including neutral and overrides. Replay after restore uses those values without sampling devices or AI again. AI callbacks must be pure functions of actor, tick, immutable configuration and simulation state. Put evolving memory in the simulation. Prediction may recompute deterministic AI from corrected state. Live source assignments are host policy outside the core snapshot.

Jump requests takeoff once. A separate sustain goal asks for continued ascent. A short tap requests only takeoff. Sustain alone cannot trigger another jump. Core owns the three-byte goal and [character motor](../crates/latch_core/src/character.rs). Net implements the source and wire traits. The motor reads the last completed contact, applies acceleration and consumes at most one request. JumpState stores grace, buffer, takeoff latch and air jumps used in the actor snapshot and hash. The level pass sweeps the resulting velocity and resolves gravity and support. The optional return rule precedes both. No source implements physics.

## Facts and responses

Intents ask for an action. Events report an outcome. Row systems update saved components for rewards and call `rows.emit(i, event)?`. Whole-world systems can use `run_world_with_output` to report events and queue removals. The pickup system indexes owned collectors, writes the winner’s Score and removes the item at tick end. Keep competing collectors and items under one authority until cross-server arbitration exists. Each tile collects locally. Successful ticks order events by key, stable kind, system declaration and call order. The tick, key, kind and zero-based occurrence identify a fact. `Simulation::events()` lasts one tick and clears on restore. A custom schedule puts `feedback::pickups()` and `feedback::returns()` before the return rule, controller and level movement. Use `controller_reporting_takeoff` when a custom rule knows whether it jumped.

The client consumes each completed tick, including catch-up. Each session keeps at most 16,384 handled identities across restores. An unseen correction up to eight ticks late can play. Older facts and identities at or below the eviction boundary stay silent, even on a long rewind. A wrong prediction can leave a sound the listener already heard. When a correction moves an event of the same actor and kind by at most eight ticks (a pickup reached two ticks later), the sound already heard stands for it and it does not play again. Restore clears notices and refreshes labels from corrected state. A changed payload with the same identity cannot play again. Walkers and cues use the same client-only `PresentationHistory`. A restore within three seconds (187 whole ticks) is a rollback, even when it exceeds the eight-tick delivery window. Restoring farther away or replacing the simulation starts a fresh history. Call `client.cues.restart()` for a deliberate restart or load inside that window. Audio and text never authorize a reward.

The walking view reports contacts after each capture. `Cues::present` drains them after presenting simulation facts. It sends successful nearby plants through `Cues::local` as typed `Footfall` values, numbered zero because a walker emits at most one contact per tick. Other local effects can use the same API with stable occurrence numbers. Local sounds have lower priority and a separate bounded queue. No pose, camera, footfall or audio state enters simulation inputs, snapshots or hashes. Never use an audible step to decide whether an enemy heard a player.

## Actor lifetime

Drive every tick through `Sources::step` or `advance`. A slot waits for its first owned actor. The latest scheduled change already due takes effect on arrival. Ghosts are read-only copies owned elsewhere. They cannot run local sources because `Simulation::get` only reads owned actors. Cancel an unused reservation with `sources.forget(key)`. For a living actor, `release` keeps writing neutral goals. Forgetting removes all routes for the key and stops writing entirely.

At each tick boundary the router checks the local entity generation. Death, loss of ownership or same-tick replacement retires the source, recorder and future assignments together. A new walker with that key starts idle. An external tape still contains the final source decision. Retain and requeue explicit core overrides separately across rollback, especially on a death tick when the row no longer exists to read back.

A bare `game.restore(&snapshot)?` keeps the routes you still have. Before the next sample, the router matches restored actors by key even if the load renumbered their handles. This keeps the current AI or controls, recorder and pending changes. It cannot resurrect deleted callbacks or rewind an already consumed change. A snapshot loaded in another game follows the same rule when you bring the router along. The simulation identity and restore counter stay outside saves and hashes.

A new spawn or ownership transfer after loading starts a new lifetime. Assignments made between samples apply to the next observed owner, after retiring the previous owner's policy. This includes `possess`, `possess_at` and `record`. A waiting reservation can still precede the first spawn. An incoming handoff carries component data only. Assign the source on the new owner.

The last 16 ticks need none of this: `Sources` keeps its assignments per tick, the answers of devices and the changes you made between ticks, and replays them when the game runs ticks again for a late intent ([rollback.md](rollback.md)). The brain of an actor that died is therefore kept for 16 more ticks. For a rollback you do by hand across a death or source swap, use `let saved = sources.save(&game);` and `sources.restore(&mut game, &saved)?;`. This in-process checkpoint restores assignments, schedules and recorder handles as they were at save time. Drop old checkpoints with the rollback window to free retired callbacks. External devices, inboxes, tape contents and mutable callback state are shared, so use recorded goals for playback.

## Audit at c908bad

| Boundary crossed or missing | Decision |
|---|---|
| Core host offered tick number without the read-only state AI needs | Now pass the same pre-step simulation to every producer. Keep game verbs out of core. |
| Core raw component inputs accept native bytes and assume padding-free layouts | Now decode remote values explicitly. Later harden the general raw and save interfaces. |
| Services exposed device flags and a closed action set alongside a legacy input type | Now separate local bindings from open typed goals and source routing. |
| Services settings and render capability placeholders describe a different window and a fixed Metal adapter regardless of device | Later make the desktop adapter report actual capabilities and apply validated settings at startup. |
| Render owned a desktop window helper and re-exported winit | Now move the helper to its PoC consumer. Keep GPU drawing in render. |
| Render scene mixes pose history, follow policy and extraction | Later separate view policy from extraction before adding camera obstruction. Both currently stay outside simulation. |
| Runtime hard-wired one key, sampling, recording, speed and bounds into Room and its event loop | Now assemble public sources, motor, client and view. Keep platform events in the desktop adapter. |
| Runtime library pulled example-only or unused subsystem dependencies into games | Now narrow normal dependencies. |
| Runtime source owned orchard art, route, title and verification | Now put the application beside examples and use public parts. |
| Legacy PoC examples still run private loops and mix input with drawing | Later migrate or archive these experiments independently. |

Framework means the host, typed sources, schedule, scene and client. Locomotion, the controller, keyboard and pad mappings, follow camera and Room are replaceable defaults. The orchard is a consumer. Room constructs Game::new, where intents feed the controller before level movement. A flat motor is available only as an explicit custom system. Assisted stair edges count as support. The client smooths supported height for the mesh and camera together, outside the snapshot and hash.
