```instructions
---
applyTo: "crates/latch_core/src/**"
---

# Latch ECS — Implementation Design (Revised)

## Overview
A fast, deterministic, cache-aware ECS designed for large-scale simulations, scripting integration, and efficient memory usage.  
Core principles:
- Fixed-layout archetypes (no per-entity heap).
- Columnar, page-based storage with power-of-two page sizes.
- Double-buffered component columns for deterministic parallelism.
- One writer per component per stage (see Binding).
- Dynamic component model supporting scripting languages.
- Batch despawning + swap-remove compaction.
- Generic PagedPool usable outside ECS.
- Fixed 16 ms tick (62.5 Hz), deterministic simulation.

**Why exactly 16 ms (62.5 Hz)?** *(Decided Dec 11 2026.)*
- The tick is at least 60 Hz, so a 60 FPS frame always has new simulation data.
- 16 ms is 2^4 ms, so the tick number is the current time in milliseconds shifted right by 4. Servers derive the tick from the wall clock without drift.
- It is fast enough for smooth gameplay while leaving time for complex simulations and scripting.
- The rollback window is 16 ticks = 256 ms (see networking.instructions.md).

Note that physics simulation tick rate can be decoupled from frame rate. The ECS will run at 62.5 Hz, but rendering can be at 60 FPS or higher with interpolation. All rendering interpolation should be done on the GPU to avoid CPU overhead.

---

## Entities
### Purpose
Lightweight identifiers for rows in archetype storage.

### Properties
- **Globally unique** `Entity` handle, 8 bytes (u64): server / generation / index split. The single-process layout is `generation << 32 | index`; the cluster layout below is a **proposal** (not yet decided).
- **Proposal (Dec 11 2026), `Entity(u64)` bit layout:** `[63..52] server (12 bits) | [51..32] generation (20 bits) | [31..0] index (32 bits)`.
  - `index()` stays the low 32 bits, as in the code today; `generation` shrinks from 32 to 20 bits and the top 12 bits name the server that minted the id.
  - No collisions: two servers can never mint the same id, because the server field differs. Server ids are unique for the cluster's lifetime and handed out by the Raft leader.
  - Migration keeps the id. The server field means "minted by", not "owned by"; ownership comes from the cell / hash ring. The receiving host indexes the foreign id in its entity map and gives it a local row; it does not renumber, so references held by other entities, clients and scripts stay valid.
  - Limits: 4096 minting servers per cluster, 4,294,967,296 indices per server, 1,048,576 reuses of one slot before generation wraps (compare generations modulo 2^20).
  - Single-player and standalone use server 0, so the layout costs nothing there.
- No per-entity heap or object allocation.
- Data lives in **Column** storage; entity only maps to `{archetype, global_idx}`.

### Storage Structures
- **World-level index**:  
  `HashMap<EntityId, EntityLoc { archetype_id, global_idx }>`
- **Archetype sidecar Column** (`entity_ids`):  
  maps `row → EntityId` inside an archetype.

### Spawning
- Constructed via **EntityBuilder**.
- World resolves archetype, allocates a new row in each Column, writes components + EntityId.

### Despawning
- Two APIs:
  - **Fast path** (from systems): use row/global index directly → push to per-archetype queue.
  - **General path**: `world.despawn(entity_id)` → lookup via global index → enqueue.
- All despawns batched and applied at end-of-tick.

---

## Components
### Purpose
Small, hot, frequently accessed data; SoA column storage.

### Dual model: Rust-native & Scripted
#### Rust Components
- Use `define_component!(Type)` macro.
- Name inferred via `std::any::type_name::<T>()` (path trimmed).
- Fields inferred via `memoffset::offset_of!` (macro helper).
- Produces a **ComponentHandle** with:
  - `id`, `name`
  - `size`, `align`, `stride` (padded to align)
  - field metadata array

#### Script/External Components
- Registered via:
  - `register_external_component_with_fields(name, size, align, stride, &[FieldMeta])`
- Field metadata includes:
  - `name`, `offset`, `type_info`, `count`

### Field Access
- Systems bind field names → offsets **once** at registration.
- Runtime access via:
  - Rust: direct struct access in typed systems.
  - Scripted: `component.read(field_name)` / `write`.

### Heavy or Static Data
- **Not** stored in components.
- Use separate **asset/resource system**.
- Components store lightweight handles:
  - e.g. `Renderable { mesh: MeshHandle, material: MaterialHandle }`.

---

## Systems
### Purpose
Transform ECS data in deterministic parallel batches.

Implemented in `latch_core::scheduler`; see `docs/system-scheduler.md`. *(Dec 2026: the code replaced the rules below that are struck through.)*

### Binding
- Every system declares `reads`, `writes` and `looks_up` (components read on other entities by `Key`), Rust and script systems alike (`System::reads::<T>()` or `System::access(&ids, ..)`). ~~Inferred from `&T`/`&mut T` parameters~~: a tile closure gets typed views from its `Chunk` instead.
- Scheduler checks, when the schedule is built:
  - The result equals running the systems one after another in their order. ~~Single writer per component per tick~~: one writer per component **per stage**; a second writer goes to a later stage and sees the first one's result (this covers Post 3's "resolvers run after systems").
  - A component looked up on other entities must not be written earlier in the tick (border copies from other servers only hold the start of the tick).
  - Fail on any of these, and on unknown access at run time.

### Execution
- Systems operate on tiles generated by the runner (at most one page, sized to L1).
- Provided slice views: `chunk.read::<T>() -> &[T]` (current buffer), `chunk.write::<T>() -> &mut [T]` (next buffer, **starting as the current value**, so partial writes are safe).
- No shared mutable data across tiles. Spawns/despawns are recorded per tile and applied at the end of the tick in key order.

### Tick passes (Systems, Relations, Resolvers)
Reddit Post 3 splits a tick into systems (previous → next), relations (previous → a structure of interacting entities) and resolvers (read and write next, one per component, after all systems). Whether this becomes the official model is **open** ([#12](https://github.com/UnbrokenTechnology/latchengine/issues/12)). Today the ordered stages above give a later writer the earlier result, and the collision resolver is a `run_world` system. What is built and what is not: [`docs/design-status.md`](../../docs/design-status.md#tick-passes-systems-relations-resolvers).

---

## Double Buffering
### Purpose
Deterministic updates under parallelism.

### Structure
- Each Column has two PagedPools:
  - `cur` (read)
  - `nxt` (write)
- Systems always read from `cur`, write to `nxt`.
- ~~At end of tick: `swap(cur, nxt)` for all columns in all archetypes.~~ At the end of each stage the scheduler swaps only the (archetype, column) pairs written in it. Between ticks only `cur` holds state; `nxt` is scratch, so snapshots and hand-overs copy `cur` alone.

---

## ArchetypeStore
### Purpose
Storage for all entities of the same component set.

### Contents
- One **Column** per component type.
- An `entity_ids` sidecar column (single-buffer).
- Batch despawn buffer.

### Page Size Selection
- Compute `bytes_per_row = sum(size_of(component)) + size_of(EntityId)`.
- Choose L2 budget (e.g., 64–256 KiB).
- `ROWS_PER_PAGE = floor(L2_budget / bytes_per_row)` → round down to nearest power-of-two.
- Ensures pages fit comfortably in L2.

### Tiling
- Tiling is done **per archetype**, using:
  - L1 size
  - `bytes_per_entity` for the system
  - `rows_per_page`
- Uses global helper (see below).

### Despawn Application
- Merge thread-local queues.
- Group by page.
- Convert `EntityId` → row via index if needed.
- Call:
  - `Column.free_bulk_swap_remove(global_idxs)`
- Fix global index for moved entities.

---

## Column<T>
### Purpose
Store one component type for an archetype.

### Structure
- `cur: PagedPool<T>`
- `nxt: PagedPool<T>`
- Element size and alignment from component metadata.
- Implements lockstep alloc/free.

### Public API
- `len_total()`
- `alloc_one() -> gidx`
- `alloc_bulk(n)`
- `slice_read(range) -> &[T]`
- `slice_rw(range) -> (&[T], &mut [T])`
- `swap_buffers()`
- `free_one_swap_remove(gidx)`
- `free_bulk_swap_remove(gidxs)`

### Quirks
- Never expose overlapping mutable slices.
- All alloc/free must apply to both buffers.

---

## PagedPool<T>
### Purpose
Generic paged object pool with stable intra-page addresses and O(1) swap-remove.

### Structure
- `rows_per_page` must be **power-of-two**.
- Page index computed via:
  - `page = gidx >> k`
  - `slot = gidx & (rows_per_page - 1)`

### Public API
- `len_total()`
- `alloc_one() -> gidx`
- `alloc_bulk(n) -> Vec<Range<usize>>`
- `write_at(gidx, T)`
- `slice_tile(range) -> Result<&[T], PoolError>`
- `slice_tile_mut(range) -> Result<&mut [T], PoolError>`
- `clamp_to_page(start, nominal_len, total_len)`
- `free_one_swap_remove(gidx)`
- `free_bulk_swap_remove(Vec<usize>)`

### Notes
- Ranges must not cross page boundaries; checked in API.
- Swap-remove moves the pool's **global** last item into the hole (bulk: highest index first), so every page but the last stays full. Columns and the `entity_ids` sidecar use this same rule.
- Generic enough to be used by audio engine, networking, etc.
- No reallocation; pages never move.

---

## Page<T>
### Purpose
Fixed-size allocation chunk used by PagedPool.

### Structure
- Backing buffer: `Box<[MaybeUninit<T>]>`
- `len`: number of initialized items
- Capacity: number of rows per page (fixed)

### API
- `alloc_one() -> idx`
- `alloc_bulk(n) -> Range<usize>`
- `write_at(idx, T)`
- `slice(range) -> &[T]`
- `slice_mut(range) -> &mut [T]`
- `pop() -> Option<T>` (removes the last item; PagedPool builds swap-remove on it)

### Notes
- Uses `assume_init_read` / `assume_init_drop`.
- Pages stay dense: swap-remove is done by PagedPool across pages, not inside a page.
- No panics in release: return `Result` where appropriate.

---

## Tile Length Computation
### Purpose
Ensure each tile’s working set fits in L1 cache.

### Helper Function (Generic)
```rust
fn compute_tile_len(
    bytes_per_entity: usize,
    l1_bytes: usize,
    rows_per_page: usize,
    alpha: f32,
) -> usize
```

Rules:
- `budget = alpha * L1`
- `tile_len = budget / bytes_per_entity`
- Clamp to `[1, rows_per_page]`
- Align to cache line multiples (64B)

Used by ECS, audio, networking, etc.

---

## Parallel Execution Model
- Each tile is processed by exactly one thread.
- Slices are page-local: no cross-page tiles.
- Tiles for all required components are zipped together in the runner.
- Double-buffering ensures no read-write conflicts.
- One writer per component per stage ensures no write-write conflicts.

---

## Despawning & Determinism
- ~~Systems push despawn requests to **per-thread** queues.~~ Tiles record despawns (see Execution).
- At end-of-tick:
  - Merge them, sorted by `Key` for determinism.
  - Convert to global indices.
  - Bulk free with swap-remove per Column.
  - Fix indices for moved entities.
- ~~After maintenance, `swap_buffers()` for all Columns.~~ Buffers are swapped per stage, only for the columns written in it (see Double Buffering).

---

## Save/Load
`Simulation::save`/`restore` (`Snapshot`) keep tick, seed and every owned column's `cur` bytes in archetype and row order (in-memory, for rollback). The persistent format below is still future work.
- Persist:
  - Archetype identifiers
  - EntityId
  - Component name → field names → raw bytes
- On load:
  - Look up components in registry.
  - Validate fields & offsets.
  - Reconstruct archetypes and rows.
- Perfect forward compatibility requires migration layer (future work).

---

## Rust Implementation Notes
- `Box<[MaybeUninit<T>]>` for stable in-page memory.
- Use `unsafe` only in:
  - pointer writes (`ptr::write`)
  - slice creation (`from_raw_parts`)
  - manual drops (`assume_init_drop`)
- Ensure no aliasing mutable references across tiles.
- Use `debug_assert!` inside hot loops; API methods return `Result`.
- Use `OnceCell` to lazily register Rust components.
- ~~Derive read/write sets automatically from Rust function signatures.~~ Systems declare them (`reads`, `writes`, `looks_up`); see Binding.
