---
applyTo: "crates/latch_net/**"
---

# Networking & Authority Model

## Core Principles

1. **Server always runs** - even single-player has embedded server
2. **Deterministic simulation** - Fixed 16 ms tick (62.5 Hz), seeded RNG
3. **Rollback networking** - client prediction + server correction
4. **Distributed authority** - multiple servers own different world regions

## Simulation Model

### Fixed Timestep

- **Tick rate**: exactly 16 ms (62.5 Hz); tick number = time in ms >> 4
- **Render**: Variable, interpolates between ticks
- **Catch-up**: Max 1 extra substep, then time dilation
- **Input**: Sampled each render, applied on next tick

### Determinism Requirements

```rust
// ✅ ALLOWED
let pos = entity.position + velocity * FIXED_DT;
let mut rng = info.rng(key); // seed, tick and entity; see docs/same-bits.md

// ❌ FORBIDDEN
let time = std::time::SystemTime::now();  // Non-deterministic
let random = rand::random();  // Non-seeded
```

No wall-clock, stable iteration order, platform-stable math.

The scheduler (`latch_core::scheduler`, `docs/system-scheduler.md`) gives the net layer one seam, used only between ticks: `Game::input_at` and `scheduler::History` (rollback of the last 16 ticks, `docs/rollback.md`), `Simulation::save`/`restore` (save files, joining), `take`/`insert` with an `EntityRecord` (hand-over, the entity keeps its `Key`), `set_ghosts` (read-only border copies of what this server's systems look up), `TickInputs` (each server applies the inputs of the entities it owns), and `state_hash` (per-server hashes add up to the whole world's). A relation entity belongs to the owner of its smaller-key endpoint (`relation_owner`).

## Rollback Networking

### Defaults

- Input buffer: 2 ticks (32 ms)
- Rollback window: 16 ticks (256 ms), right at the lower limit of human reaction time; longer windows cause visible rubber banding
- Authority: Server-authoritative
- Transport: UDP/QUIC with reliable channels

### Flow

1. Client predicts locally (instant feedback)
2. Client sends inputs to server
3. Server runs authoritative sim
4. Server sends state deltas to client
5. Client rolls back and resimulates
6. Client blends corrections (2-3 frames)

Average input-to-action latency: ~8 ms (half a tick).

### State history

- Target: keep the states of the last 16 ticks next to the current one (Reddit Post 2: extra "previous" states, "1-tick ago", "2-ticks ago", ...). A tick-stamped input that arrives late restores its tick and re-simulates to now. Replay gives the same bits on any number of servers.
- Built: `Simulation::save`/`restore` copy one whole tick boundary (`Snapshot`); restore and re-run give the same bits (`tests/schedule_replay.rs`, `tests/schedule_two_servers.rs`).
- Built: the 16-tick history and tick-stamped late inputs ([`docs/rollback.md`](../../docs/rollback.md)); the embedded server, its client and the transport traits ([`docs/embedded-server.md`](../../docs/embedded-server.md)).
- Not built: a transport over a network (QUIC, deltas, CRC), [#25](https://github.com/UnbrokenTechnology/latchengine/issues/25).
- Storage chosen: copies of the columns written, the others shared. See [`docs/design-status.md`](../../docs/design-status.md#networking-and-rollback-buffers).

## World Authority

### Cells

- Fixed spatial regions (~192 m grid, tunable)
- One cell = one authoritative server instance
- Handoff via snapshot → transfer → resume (no dual authority)
- Built for servers in one process: the exchange, hand-over and border copies ([`docs/border-exchange.md`](../../docs/border-exchange.md)). Which server owns a cell is one function, `latch_net::authority::AuthorityMap`; the hash ring is not built.

> **Idea to try (not decided, not implemented):** assign servers contiguous ranges of cells along a Hilbert curve, sized by entity count, and rebalance by moving range boundaries. See `docs/hilbert-curve-sharding.md`. The fixed cells and consistent hash ring described here remain the current design.

### Combat Bubbles

- Spawned on engagement
- 62.5 Hz with 16-tick rollback
- Covers active combatants (~2-16 players)
- Merges back after disengagement

### Client Flow

```
Inputs → Server → Authoritative Sim → Deltas → Client Rollback → Visual Blend
```

## Self-Organizing Servers

### One Binary, Multiple Roles

Single executable can be leader, worker, or relay (roles are logical).

### Discovery & Control

- **LAN**: UDP multicast/mDNS
- **WAN**: --join seed.host:7946
- **Membership**: Gossip protocol (SWIM-style)
- **Leader election**: Embedded Raft (no external etcd)
- **Scheduling**: Consistent hash ring

### Lifecycle

1. Node boots → joins gossip
2. Syncs ring state
3. Leader assigns cells/bubbles
4. Automatic reassignment on failure

### Deployment Modes

**Solo**: `node --solo` (leader + worker + relay, SQLite)
**Cluster**: `node --join seed` on each box
**Kubernetes**: Watches SRV/Lease, auto-joins (optional, never required)

### Security

- mTLS between nodes (rotating certs)
- Raft prevents split-brain
- Leader re-election ~2s
- Web admin UI (token auth, disable via flag)

## Replication

### State Serialization

- Per-archetype ECS pages
- Per-tick CRC for validation
- Delta compression for bandwidth

### Interest Management

- Spatial cells + team/party channels
- Auto-budget: entities/tick and bytes/tick
- Prioritize nearby/relevant entities

## Lag Compensation

Server maintains rewind buffer:
- Hit tests rewind to client's view timestamp
- Instant local feedback
- Silent reconciliation if prediction matches

## Default Settings (Recommended)

```rust
const TICK_MS: u32 = 16; // 62.5 Hz
const INPUT_BUFFER_TICKS: u32 = 2;
const ROLLBACK_WINDOW_TICKS: u32 = 16;
const CELL_SIZE_METERS: f32 = 192.0;
const BUBBLE_SIZE_PLAYERS: usize = 16;
const TARGET_RTT_MS: u32 = 40;
```

## MMO Scaling

- Cell size: 128-256 m with 2-cell hysteresis
- Bubble size: 2-16 players
- Target RTT: ≤40 ms (~2.5 ticks)
- Workers auto-balance load via consistent hashing
