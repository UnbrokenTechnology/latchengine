# Design status: built, decided, ideas and open questions

The design of Latch is spread over `.github/instructions/`, `docs/`, the issues, four Reddit posts and early plans that later commits shortened. This page collects the ideas that were missing or scattered and says, for each one, how far it has got. It decides nothing new.

| Label | Meaning |
|---|---|
| **Built** | On `main`, with the code or test named. |
| **Decided** | A target recorded in the docs or in an issue comment, not built yet. |
| **Idea** | Proposed in a source below, never decided. |
| **Alternative** | An option that was compared, not chosen. |
| **Open** | A question with no decision. |
| **Superseded** | Replaced by something later, kept so old text is not mistaken for the plan. |
| **Lost** | Existed once but was never pushed and no longer exists. |

Sources:
- Reddit posts: [P1](https://www.reddit.com/r/gamedevscreens/comments/1oromjf/) (Nov 8 2025), [P2](https://www.reddit.com/r/gamedevscreens/comments/1oxxd6g/) (Nov 15 2025), [P2 replies](https://www.reddit.com/r/gameenginedevs/comments/1p1eeyt/) (Nov 19–20 2025), [P3](https://www.reddit.com/r/gameenginedevs/comments/1p3y4cg/) and its replies (Nov 22–29 2025), [P4](https://www.reddit.com/r/gameenginedevs/comments/1plxuzw/) (Dec 13 2025).
- The first full project plan, [`.github/copilot-instructions.md` at f380b2c](https://github.com/UnbrokenTechnology/latchengine/blob/f380b2c/.github/copilot-instructions.md) (Nov 7 2025). It was shortened in c14c812, which also removed `docs/static-component-model.md` and other notes ([as of 5a5656a](https://github.com/UnbrokenTechnology/latchengine/tree/5a5656a/docs)).
- The Dec 11 2026 decisions: [PR #34](https://github.com/UnbrokenTechnology/latchengine/pull/34) and the comments on the linked issues.

## Tick passes: Systems, Relations, Resolvers

P3 describes three kinds of work in a tick:

- **Systems**: read the previous state and write the next state. One system writes each component; any number read it. Systems are pure functions.
- **Relations**: read the previous state and write a structure that finds entities affecting one another (for example "colliding"). They are not pure functions. Accelerators such as the spatial grid fall here ([#12 comment](https://github.com/UnbrokenTechnology/latchengine/issues/12#issuecomment-7625471074)).
- **Resolvers**: read and write the next state, never the previous one. One resolver per component; resolvers run after all systems. For each relationship, copy the entities into a scratch buffer, solve it iteratively, copy the values back.

The tick is: all systems, then all relations, then all resolvers. The resolver pass exists because iterative solving needs each pass to see the previous pass, and the previous state is stale for that (P3, "Double-Buffers Fail").

| Part | Status | Where |
|---|---|---|
| Systems run in their listed order; the result equals running them one after another | **Built** | [system-scheduler.md](system-scheduler.md), `crates/latch_core/src/scheduler/schedule.rs`, `tests/schedule_build.rs` |
| A later writer of a component goes to a later stage and sees the earlier result. This is how "resolvers run after systems" is met today | **Built** | [ecs.instructions.md, Binding](../.github/instructions/ecs.instructions.md) |
| Copy into a buffer, solve in passes, write back once | **Built** for contacts: the region resolver is a `run_world` system | `crates/latch_core/src/collision/region_resolver.rs`, [PR #42](https://github.com/UnbrokenTechnology/latchengine/pull/42) |
| A relation that has its own state is an entity, owned by the owner of its smaller-key endpoint | **Built** | `scheduler/relation_owner.rs`, [system-scheduler.md, Servers and relations](system-scheduler.md#servers-and-relations) |
| A relation with no state (two bodies touching) needs no owner: every server that sees it solves it and gets the same bits | **Built** (order-free solver, off by default) | [order-free-solver.md](order-free-solver.md), PRs [#48](https://github.com/UnbrokenTechnology/latchengine/pull/48)–[#50](https://github.com/UnbrokenTechnology/latchengine/pull/50) |
| Relation and Resolver as engine kinds next to System; a resolver declares the relations it consumes; two resolvers on one component fail the build | **Idea**, not built | [#12](https://github.com/UnbrokenTechnology/latchengine/issues/12) |
| Contacts as a relation the scheduler knows, readable by game code ("what am I touching?") | **Idea** | [#12](https://github.com/UnbrokenTechnology/latchengine/issues/12) |
| Making the three passes the official tick model in the ECS doc | **Open** ([#12 comment](https://github.com/UnbrokenTechnology/latchengine/issues/12#issuecomment-7625471074)). The scheduler covers the ordering without it. | – |

Known gaps:
- `crates/latch_core/src/ecs/query/` still has the older `RelationBuffer` and `QueryRegistry` beside the query views. Collision no longer uses them, and the scheduler's relations are not built on them.
- `run_world` systems see no border copies unless they use `run_world_with_copies` ([system-scheduler.md](system-scheduler.md#not-done-yet)).

Alternative for "solve every relation generically": contacts and joints both write position, so one resolver per relation kind would break the one-resolver-per-component rule and undo each other's work. One motion resolver that takes several relation kinds, each giving "find my pairs" and "correct this pair", keeps the rule. Not decided.

Superseded as a workaround for ordering: the combining-system pattern in the P2 replies (four systems write four components, a fifth combines them, with a one-tick delay). With ordered stages the combining system sees this tick's values, so the delay is gone. Splitting writers per component is still the way to avoid two writers.

Idea, not built: "sub-tick processing for graph coloring" at borders for cross-entity work (P2 replies).

## ECS

| Item | Status | Where |
|---|---|---|
| Paged pools with power-of-two pages; page by bit shift | **Built** | `crates/latch_core/src/pool/`, [ecs.instructions.md](../.github/instructions/ecs.instructions.md) |
| Swap-remove keeps every page but the last full; columns and `entity_ids` follow one rule | **Built** | [PR #38](https://github.com/UnbrokenTechnology/latchengine/pull/38) |
| Components fixed at spawn (static component model) | **Built** | `.github/copilot-instructions.md` "ECS" |
| `Key` (stable `u64`) for identity across servers; `Entity` stays a local slot + generation | **Built** | `scheduler/key.rs` |
| `Entity(u64)` with a 12-bit server field | **Idea**, written into the ECS doc as a proposal | [ecs.instructions.md, Entities](../.github/instructions/ecs.instructions.md) |
| Tile length from L1 | **Built** as a per-simulation tile size from the detected L1 (`scheduler/simulation.rs`); the `compute_tile_len` helper in the ECS doc does not exist | – |
| Page size from an L2 budget (64–256 KiB) instead of the whole L2 | **Decided**, not built | [#9](https://github.com/UnbrokenTechnology/latchengine/issues/9) |
| One `Transform` or separate `Position`/`Rotation`/`Scale` | **Open** | [#21 comment](https://github.com/UnbrokenTechnology/latchengine/issues/21#issuecomment-7625473774) |
| At registration, pre-compute each system's read/write size and pre-allocate a scratch buffer of page pointers (P2) | **Idea**; the scheduler fetches typed views per tile instead | – |
| Components that switch on and off ("is on fire"): a bool flag and an early exit (P2 replies). The replies note the cost: every entity is loaded into L1 just to branch | **Open** | – |
| Optional data without changing archetype: `Option<T>` or a sentinel inside a component; different shapes as different archetypes; temporary effects (buffs, status) in a container component | **Idea** from the removed [static-component-model.md](https://github.com/UnbrokenTechnology/latchengine/blob/5a5656a/docs/static-component-model.md#edge-cases). Its example uses `Vec` and `f32`, which the no-heap and fixed-point rules now forbid | – |
| Prefabs / templates for spawning | **Idea** (same file, "Future Considerations") | – |

## Networking and rollback buffers

| Item | Status | Where |
|---|---|---|
| Tick of exactly 16 ms | **Built**: `TICK_DURATION` and the game host | `crates/latch_core/src/time.rs`, `game.rs` |
| Tick number = wall-clock milliseconds >> 4, so servers agree on the tick without talking | **Decided**, partly built: `time::tick_at(ms)` does the shift; the server takes its tick from its own clock, counted from its start, not from a shared wall clock | `crates/latch_core/src/time.rs`, [#35](https://github.com/UnbrokenTechnology/latchengine/issues/35) |
| A tick depends only on the state at its start and its inputs, so restore + re-run gives the same bits, on any number of servers or threads | **Built** and tested in one process (one to four servers) | `tests/schedule_replay.rs`, `tests/schedule_two_servers.rs`, `crates/latch_net/tests/border_exchange.rs` |
| The same bits on every CPU and operating system | **Built** and tested on Windows x86-64 and macOS arm64, not yet on Linux | [same-bits.md](same-bits.md), `crates/latch_net/tests/golden_replay.rs`, [#14](https://github.com/UnbrokenTechnology/latchengine/issues/14) |
| One authoritative server per 192 m cell; hand-over as snapshot, transfer, resume; read-only border copies | **Built** for servers in one process, any number and any assignment of cells; links between bodies are refused at present | [border-exchange.md](border-exchange.md), [#27](https://github.com/UnbrokenTechnology/latchengine/issues/27) |
| Save and restore the whole owned state at a tick boundary (`Snapshot`: tick, seed, every owned column's current buffer) | **Built** | `scheduler/snapshot.rs`; snapshot cost in `examples/schedule_bench.rs` |
| Bytes from scripts, the network and saves are checked against the declared component layout; a save whose layout changed is refused | **Built**: `Snapshot::to_bytes`/`from_bytes`, `define_component!(T { fields }, "name")` | `ecs/layout.rs`, [scheduler docs](system-scheduler.md#when-a-component-changes) |
| After `Game::restore`, the caller queues recorded inputs again from `next_tick()` | **Built** | [GETTING_STARTED.md](../GETTING_STARTED.md) |
| Presentation survives rollback: no repeated sound or reward when a tick is replayed | **Built** | [architecture-layers.md](architecture-layers.md), `crates/latch_render/src/history.rs`, `crates/latch_runtime/src/cues.rs` |
| Rollback window of 16 ticks (256 ms) | **Decided** | [networking.instructions.md](../.github/instructions/networking.instructions.md#rollback-networking), [#26 comment](https://github.com/UnbrokenTechnology/latchengine/issues/26#issuecomment-7675114185) |
| Keep past states next to "previous" and "next": "1-tick ago", "2-ticks ago", ... (P2: "say, 8 or 10"; P2 replies: "16 or so") | **Built**, 16 deep: `scheduler::History`, kept by `Game` every tick | [rollback.md](rollback.md), `crates/latch_core/src/scheduler/history.rs` |
| Tick-stamped inputs; a late input restores its tick and re-simulates to now | **Built** in the game loop (`Game::input_at`, `Remote::receive`); an input older than the window is refused. Fed by the in-process transport | [rollback.md](rollback.md), [embedded-server.md](embedded-server.md), `crates/latch_core/tests/rollback.rs`, `crates/latch_runtime/tests/rollback.rs` |
| A server always runs, also in single player: the client sends inputs and shows the server's state | **Built** in one process, with a transport trait: `Server`, `Player`, `latch_net::transport` | [embedded-server.md](embedded-server.md), [#25](https://github.com/UnbrokenTechnology/latchengine/issues/25) |
| Server to client: per-tick deltas with a CRC, over QUIC | **Decided**, not built: whole states by reference in one process | [#25](https://github.com/UnbrokenTechnology/latchengine/issues/25) |
| Client prediction and input lead for a connection with travel time | **Open** | [embedded-server.md](embedded-server.md#not-built) |
| Spawns from outside the tick (a player joining) logged as inputs | **Built** for `Game::spawn` (logged per tick, added again when the tick is run again); despawns from outside the tick have no call yet | [rollback.md](rollback.md) |
| How to store the 16 past states: a full snapshot per tick, copies of only the pages written, or deltas | **Built**, measured: copies of the columns written, into reused buffers; columns not written are shared. Per page and without a copy are **ideas** | [rollback.md](rollback.md#what-it-costs) |
| A server knows from the tick clock that it is falling behind and sheds load to nearby servers (P2 replies) | **Idea** | – |
| Servers join and leave like pods; work moves to new ones (P2) | **Idea**; gossip, Raft and the hash ring are in the networking doc, load-driven moves are not | [#27](https://github.com/UnbrokenTechnology/latchengine/issues/27) |
| Assign servers contiguous Hilbert-curve ranges sized by entity count | **Idea** | [hilbert-curve-sharding.md](hilbert-curve-sharding.md), [#18](https://github.com/UnbrokenTechnology/latchengine/issues/18) |
| Background work queue: about 1.5 ms per frame for pathfinding, streaming and AI; jobs yield with resume tokens; deterministic jobs run on snapshots and commit at the next tick | **Idea** from the first plan ("11.3 Work Queue"); only the budget survived, in the defaults table | – |
| Optional state-hash challenges between nodes; per-session tokens | **Idea** from the first plan ("11.4") | – |

Superseded: the first plan's 60 Hz tick and 8-tick (133 ms) rollback window.

## Physics

| Item | Status | Where |
|---|---|---|
| Integer positions, 1 unit = 10 µm; fixed point wherever possible, `f32` at the GPU only | **Decided**, partly met: state is whole numbers; collision and level code still compute in floating point with exact operations, proven to give the same bits ([same-bits.md](same-bits.md)) | [#36](https://github.com/UnbrokenTechnology/latchengine/issues/36) |
| Region resolver: copy a region into a buffer, iterate, write back; no crash past one page | **Built** | [PR #42](https://github.com/UnbrokenTechnology/latchengine/pull/42) |
| No tunnelling without P3's terminal velocity of "diameter − 1" (P3 replies: switch to swept tests when a body moves more than its smallest size) | **Built** as swept contacts: nothing tunnels at any speed the `i16` velocity allows. The terminal velocity is **superseded** | [PR #43](https://github.com/UnbrokenTechnology/latchengine/pull/43), `collision/sweep_toi.rs`, `tests/region_resolver_tunnelling.rs` |
| Stop solving settled grains, so cost follows the surface, not the volume (P3) | **Built** as sleeping; locked sleeping makes a sleeping pile one body (off by default) | [locked-sleeping.md](locked-sleeping.md), [#55](https://github.com/UnbrokenTechnology/latchengine/issues/55), [#57](https://github.com/UnbrokenTechnology/latchengine/issues/57) |
| Mark resting entities instead of reordering them, because game logic still runs on them (P3 replies) | **Built**: each grain carries a rest counter; rows are not moved | `collision/rest_state.rs`, [locked-sleeping.md](locked-sleeping.md) |
| Same result on several servers as on one | **Built** for the order-free solver. The default solver breaks ties by `Key`, but each server cuts its own regions, so shared borders need the order-free solver | [order-free-solver.md](order-free-solver.md), [system-scheduler.md, Collision order](system-scheduler.md#collision-order) |
| Spheres of mixed sizes and masses, distance links | **Built** | [order-free-solver.md](order-free-solver.md) |
| Upright character, boxes, ramps, stairs | **Built** | [solid-level.md](solid-level.md), [walking.md](walking.md) |
| Capsules, boxes and ball joints as general bodies | **Decided** as later work | [#51](https://github.com/UnbrokenTechnology/latchengine/issues/51) |
| 100,000 awake grains in one 16 ms tick | **Open** (208–248 ms today) | [#54](https://github.com/UnbrokenTechnology/latchengine/issues/54) |
| Uniform grid as the default accelerator; BVH for ray casts and mixed sizes | **Built**: grid, BVH and inverted index as query views. SAP, CSR graph and event index not built | [query_accelerator_design.md](query_accelerator_design.md), [#33](https://github.com/UnbrokenTechnology/latchengine/issues/33) |
| Hilbert-ordered grid cells for cache locality (P4 replies) | **Idea**, benchmark first | [#18](https://github.com/UnbrokenTechnology/latchengine/issues/18) |

Alternatives compared, none chosen:
- Velocity-first impulse solvers (fix approach speeds, move last), as in [Box2D](https://box2d.org/files/ErinCatto_SequentialImpulses_GDC2006.pdf), against the position-based "move, then push apart" family that Latch uses.
- Speculative contacts: limit the approach speed of near pairs so they at most touch by the end of the tick ([Catto, GDC 2013](https://box2d.org/files/ErinCatto_ContinuousCollision_GDC2013.pdf)).
- Passes that read only the previous pass (Jacobi): a push travels one neighbour per pass, so border copies K neighbours deep give an exact answer for K passes. Passes that read values updated in the same pass (Gauss-Seidel) can carry a push through a whole line in one pass.
- Start each tick from last tick's answer (warm starting) to need fewer passes for resting piles.

## Rendering effects

| Item | Status | Where |
|---|---|---|
| Sun, sky, ambient, shadows and distance fog on by default, each with a setting | **Built** (wgpu) | [GETTING_STARTED.md](../GETTING_STARTED.md), `crates/latch_render/src/camera.rs` |
| Frustum culling | **Built** in the 3D scene | `crates/latch_render/src/scene.rs` |
| Fog, transparency and shadows work without rendering code; reflections, water and light rays are cheap to add | **Decided** as goals, provisional | [rendering.instructions.md](../.github/instructions/rendering.instructions.md#fog-transparency-shadows-goals-only-provisional) |
| A library of built-in effects, each a checkbox: alpha fog, volumetric clouds, water, smoke, shadows, lighting, and fur on any mesh (grass on a plane) (P2) | **Idea** | – |
| No user shaders, so every shader is compiled ahead of time per target and games start in under a second (P2) | **Idea**; "custom shaders" is a listed non-goal, while the Dec 11 note allows an engine-owned shader language. **Open** which | [rendering.instructions.md](../.github/instructions/rendering.instructions.md#fog-transparency-shadows-goals-only-provisional) |
| Viewports: render to a virtual screen and show it anywhere (monitors, reflections, pixel-art upscaling) (P2) | **Idea** | – |
| Effect IR: author once, compile to shaders and to software-rasterizer functions | **Idea** (future) | [software-rasterizer.md](software-rasterizer.md), [#24](https://github.com/UnbrokenTechnology/latchengine/issues/24) |
| Capability probe, strategy per feature, auto-scaler | **Decided**, not built | [#22](https://github.com/UnbrokenTechnology/latchengine/issues/22) |
| Which tier gets which effect technique | **Open** | – |

## Scripting

| Item | Status | Where |
|---|---|---|
| Any language over one FFI; WASM never mandatory; native code first-class | **Decided** | [copilot-instructions.md, Scripting Model](../.github/copilot-instructions.md#scripting-model) |
| TypeScript or C# first | **Open** | same |
| Interpreted scripts in dev (QuickJS), compiled in ship builds | **Decided**; the poc3 demos do not compile | [#20](https://github.com/UnbrokenTechnology/latchengine/issues/20), [wasm-ffi-architecture.md](wasm-ffi-architecture.md) |
| Game logic gets whole pages of a column, not one call per entity; all game state stays in engine memory (needed for rollback) | **Idea** from a Rust/C# test, not decided | [#20](https://github.com/UnbrokenTechnology/latchengine/issues/20) |

## Benchmarks

| Item | Status | Where |
|---|---|---|
| Criterion timings plus an instruction and cache counter harness reading the CPU's performance counters, behind a `#[benchmark]` macro (P4) | **Lost**: the original crates were never pushed. Issue #17 tracks the rebuild | [#17](https://github.com/UnbrokenTechnology/latchengine/issues/17) |
| Scheduler, query view, region resolver and order-free solver benchmarks | **Built** | `crates/latch_core/examples/` |

## From the first plan, not carried over

These sections of the [f380b2c plan](https://github.com/UnbrokenTechnology/latchengine/blob/f380b2c/.github/copilot-instructions.md) were dropped when it was shortened. None was decided again.

- **Feature contracts**, each with a fallback: sRGB textures (hardware, or linear plus manual gamma), derivatives (`dFdx`/`dFdy`, or finite differences), texture arrays (or atlases), reflections (static cubemap, or a screen-quad fake), visibility (frustum always; occlusion queries on GPU; PVS for static geometry). The rows kept are in [rendering.instructions.md](../.github/instructions/rendering.instructions.md#strategy-examples).
- **Risks**: too many formats and tools (keep one runtime format, sandbox converters); determinism drift (lint, golden replays, CI, fixed compiler flags for SIMD); AssemblyScript subset friction (stdlib, arenas, "perf recipes"); WebGL differences (probes, cross-browser CI).
- **MVP acceptance**: desktop editor with live reload; stable ECS and job system; Effect IR v1 with downgrade rules; glTF and KTX2 import, audio; QuickJS in dev, AssemblyScript to WASM in ship; save and settings services; deterministic replays; Code-OSS extension pack and Git/LFS UI; a web build.
- **Developer experience**: starter projects ("Retro 3D", "Low-poly 3D", "2D sprite"), playbooks (asset import, determinism, replay debugging), troubleshooting guides.
