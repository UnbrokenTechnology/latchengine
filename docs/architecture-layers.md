# Who decides what happens in a tick?

[Architecture](architecture.md) is the target for authority and deployment. Today a local host runs the simulation in process. The diagram below shows Rust dependencies, not message flow. Follow the [principles](principles.md) when adding a default.

```
game or demo → runtime (desktop client, local bindings, Room)
                     → render (read-only view) → core
                     → services (sources, character rules) → core
headless game        → services → core (clock, tick inputs, ECS, schedule)
```

Higher layers can use lower public parts directly. Render and services are peers. Neither owns the clock. Core can depend on foundational math, storage, metrics and environment support. No platform, renderer or runtime dependencies in the simulation or intent path. Camera orbit is local. A client resolves movement to world space before transmission.

## The boundary

A **typed intent component** holds one actor's goal for one tick. We use the existing sorted tick inputs, snapshots and component IDs. One locomotion value packs two signed directions and jump into three bytes before actor and tick framing. A game adds a plain component for a separate verb. Systems read columns in batches. This costs one input write per driven actor per tick, including idle actors. Measure 10,000 actors before changing storage.

A **queue of commands** fits several ordered casts in a tick. It also needs ordering across senders, duplicate handling, queue snapshot rules and a reduction to current movement. A closed command enum puts games back in the engine. Prefer an explicit bounded list as a game's typed intent if order really matters.

Sources read the same pre-tick state. One source owns each (actor, intent type). Possession replaces it at the next boundary, including scheduled changes during catch-up. Scheduled changes apply after immediate ones. The last assignment for that tick wins. Unassigned walkers start idle. Release, timeline gaps and missing packets mean neutral, never repeat last tick. An explicit queued component overrides the source for that tick. Record resolved values, including neutral and overrides. Replay after restore uses those values without sampling devices or AI again. AI callbacks must be pure functions of actor, tick, immutable configuration and simulation state. Put evolving memory in the simulation. Prediction may recompute deterministic AI from corrected state. Live source assignments are host policy outside the core snapshot.

Jump requests takeoff once. A separate sustain goal asks for continued ascent. A short tap requests only takeoff. Sustain alone cannot trigger another jump. The future controller owns buffer expiry, ground grace and consumption in snapshotted ticks for every source. It takes desired displacement to world queries. No source implements physics.

## Actor lifetime

Drive every tick through `Sources::step` or `advance`. A slot waits for its first owned actor. The latest scheduled change already due takes effect on arrival. Ghosts are read-only copies owned elsewhere. They cannot run local sources because `Simulation::get` only reads owned actors. Cancel an unused reservation with `sources.forget(key)`. For a living actor, `release` keeps writing neutral goals. Forgetting removes all routes for the key and stops writing entirely.

At each tick boundary the router checks the local entity generation. Death, loss of ownership or same-tick replacement retires the source, recorder and future assignments together. A new walker with that key starts idle. An external tape still contains the final source decision. Retain and requeue explicit core overrides separately across rollback, especially on a death tick when the row no longer exists to read back.

Use `let saved = sources.save(&game);` and `sources.restore(&mut game, &saved)?;` for in-process rollback across death. This pairs a core snapshot with the assignments, schedules and recorder handles. Restore rebinds rebuilt entity handles by key. Only retained checkpoints keep retired callbacks alive. Drop old checkpoints with the rollback window. A bare game restore cannot recover deleted callbacks. For playback use a fresh router with recorded intents. The checkpoint shares external handles and cannot rewind a device, packet inbox or mutable callback state.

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

Framework means the host, typed sources, schedule, scene and client. Locomotion, the flat motor, keyboard and pad mappings, follow camera and Room are replaceable defaults. The orchard is a consumer.
