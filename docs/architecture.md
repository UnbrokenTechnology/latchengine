# Latch Engine Architecture

See [current implementation layers](architecture-layers.md) for dependency rules and local defaults. This page describes the deployment target.

## Overview

Latch is a **server-authoritative, deterministic, cross-platform** game engine with distributed world authority.

## Core Principles

1. **Server Always Runs**: Even in single-player, a server process manages game state
2. **Deterministic Simulation**: Fixed 16 ms tick (62.5 Hz), seeded RNG, replay-friendly
3. **Distributed Authority**: Multiple servers can own different spatial regions (cells)
4. **Handle-Based Scripting**: Scripts use opaque handles, never raw pointers
5. **Hot Reload First**: Dev iteration speed is paramount

## System Layers

These are logical responsibilities. The arrows below do not prescribe Rust dependencies.

```
┌────────────────────────────────────────┐
│  Game Scripts (TypeScript/WASM)        │
└────────────┬───────────────────────────┘
             │ FFI Layer (handles only)
             ↓
┌────────────────────────────────────────┐
│  Services Layer                        │
│  (Achievements, Save, Settings)        │
└────────────┬───────────────────────────┘
             │
             ↓
┌────────────────────────────────────────┐
│  Rendering (client-side only)          │
│  - Backend abstraction                 │
│  - Strategy selection                  │
│  - Auto-scaling                        │
└────────────────────────────────────────┘

┌────────────────────────────────────────┐
│  Network Authority Layer               │
│  - Authoritative server, input sources │
│  - Cell assignment                     │
│  - Gossip/Raft                         │
│  - Client-server sync                  │
└────────────┬───────────────────────────┘
             │
             ↓
┌────────────────────────────────────────┐
│  Core Simulation                       │
│  - ECS (authority-aware)               │
│  - Jobs scheduler                      │
│  - Fixed timestep                      │
│  - Deterministic math                  │
└────────────────────────────────────────┘
```

## Key Concepts

### Cells

World is divided into fixed spatial regions (~192m grid). Each cell has one authoritative server at a time. Servers in one process exchange their borders and hand entities over: see [border-exchange.md](border-exchange.md).

### Combat Bubbles

Temporary high-frequency simulation regions spawned during combat. Merge back after disengagement.

### Determinism

- Fixed 16 ms tick (62.5 Hz)
- Seeded RNG (no `rand::random()`)
- No wall-clock reads in gameplay
- Stable iteration order (ECS)
- The same bits on every CPU, proven by recorded games: see [same-bits.md](same-bits.md)

### Rollback Networking

- Client predicts immediately
- Server runs authoritative sim
- Client rolls back and resimulates on correction
- 2-tick input buffer, 16-tick (256 ms) rollback window
- The game loop keeps the 16 ticks and runs again from a late intent by itself: see [rollback.md](rollback.md)
- The server runs on its own thread in every game, also in single player: see [embedded-server.md](embedded-server.md)

## Crate Responsibilities

| Crate | Purpose |
|-------|---------|
| `latch_core` | ECS, jobs, time, deterministic math |
| `latch_render` | Rendering backends and abstraction |
| `latch_net` | The authoritative server, input sources and seats, transport between server and client; authority, cells, gossip |
| `latch_script` | QuickJS/WASM runtime, FFI layer |
| `latch_asset` | Asset pipeline, loaders |
| `latch_audio` | Audio playback, mixing |
| `latch_services` | Interfaces to external services, one API for every platform (achievements, saves, settings); placeholders today |
| `latch_runtime` | Minimal game player binary |
| `latch_editor` | Editor GUI application |

## Threading Model

- **Main thread**: Graphics/audio APIs (platform requirement)
- **Sim thread**: Fixed 16 ms (62.5 Hz) tick, ECS updates
- **Job threads**: Work-stealing pool for parallel systems
- **Net thread**: I/O, replication

## Memory Model

- **Rust owns all memory**: Scripts get handles
- **Component access**: Bounded views or copy-out structs
- **Dev (QuickJS)**: GC allowed, budget-tracked
- **Ship (WASM)**: Linear memory, arena allocators

## Security

- mTLS between servers
- Server-authoritative (no client trust)
- WASM sandbox for mods (desktop only)
- Script capability tokens
