# Generic Query Accelerator System Design

## 0. What is built

The grid, the BVH and the inverted index are built and wired into the scheduler ([#33](https://github.com/UnbrokenTechnology/latchengine/issues/33)). Sections 1 to 12 are the design they come from; where the two differ, this section is right. Code: `crates/latch_core/src/ecs/query/`.

| View | Question | Calls |
|---|---|---|
| `SpatialGrid` (the default) | what is near, by center | `for_each_near`, `nearest` |
| `Bvh` | what does this ray hit; what is near, by surface, when sizes differ | `first_hit`, `first_hit_where`, `hits`, `for_each_near` |
| `InvertedIndex` | who has this value (faction, team) | `get`, `values` |

"What is near" and "what does this ray hit" need no registration: every schedule offers both on `Position`.

```rust
define_range!(Sight, 50 METERS);

System::new("look")
    .reads::<Position>()
    .writes::<Target>()
    .queries::<Position, Bvh>()
    .each(|chunk| {
        let bvh = chunk.query::<Position, Bvh>()?;
        // bvh.first_hit(&Ray::within::<Sight>(from, to))
        Ok(())
    })
```

**How far.** A query takes a distance of a named range, never a plain number: `Sight::full()`, `distance!(Sight, 3 METERS)`, or `Sight::up_to(units)` for a distance from game data, which is shortened to the range. A ray is shortened the same way. A fixed distance beyond its range does not compile, and neither does a range beyond the [limits of the world](border-exchange.md#the-margin), 60 m unless the game states others.

Other components opt in when the schedule is built:

```rust
let mut views = QueryViews::standard();
views.register::<Faction, _>(InvertedIndex::default()); // Faction implements Attribute
let schedule = Schedule::build_with_views(systems, views)?;
```

A game can write its own view with the `QueryView<T>` trait.

**When.** The views that some system declares are built once per tick, after the inputs and before the first system, from owned entities and border copies. They show the state at the start of the tick. A view no system declares costs nothing. A system may not query a view after an earlier system wrote a component the view is built from: `Schedule::build` refuses it, as it does for lookups.

**Order.** Answers come in an order fixed by the place in the world and the `Key`: the grid by cell then key, the BVH by Morton code then key (level boxes first), `hits` by distance along the ray then key, the index by value then key. Threads, storage order and which server owns what do not change it. All of it is integer math.

**State.** Views are scratch: not in snapshots, hashes or history. After a rollback they are built again.

**Limits.**
- A range counts from the point the query asks about. With several servers that point must be where the entity is: one that asks about a point 40 m ahead looks 40 m farther than its range says, and nothing notices. The index and a game's own views have no range: they list only what this server has. To follow one known entity at any distance, see [globally visible entities](border-exchange.md#planned-globally-visible-entities).
- A grid search whose radius covers more than about two cells per entity scans everything instead, and allocates.
- A ray has 2^30 steps between its ends; a hit is the first step inside a shape. An odd diameter counts 5 micrometers short in radius.

**Not built:** sweep-and-prune, CSR graph, event index, `for_pairs`, swept shapes, incremental updates. Collision and the level index still use their own structures.

### Cost

Average / median / slowest ms per tick over 60 ticks, after 10 to warm up. Machine: Kevin, Windows x86-64, 24 threads. One body per cubic meter in a layer 4 m high, all moving. "Build" is the whole rebuild; every other row asks one question **per body**, for all bodies, on all threads. The loop over everything runs at 10,000 bodies only.

`cargo run --release -p latch_core --example query_bench`

Alike sizes (radius 0.1 to 0.5 m):

| Part | 10,000 bodies | 100,000 | 1,000,000 |
|---|---|---|---|
| grid: build | 0.24 / 0.23 / 0.36 | 0.84 / 0.84 / 0.90 | 3.85 / 3.81 / 4.15 |
| BVH: build | 0.39 / 0.39 / 0.42 | 1.14 / 1.14 / 1.24 | 8.82 / 8.76 / 9.54 |
| index: build | 0.20 / 0.20 / 0.24 | 1.19 / 1.18 / 1.26 | 5.02 / 4.99 / 5.50 |
| grid: centers within 1 m | 0.38 / 0.38 / 0.47 | 2.35 / 2.32 / 2.66 | 31.31 / 30.97 / 35.65 |
| BVH: surfaces within 0.5 m | 0.37 / 0.40 / 0.44 | 3.10 / 3.08 / 3.33 | 43.04 / 42.41 / 54.54 |
| BVH: first hit of a 50 m ray | 1.61 / 1.59 / 2.37 | 17.35 / 17.25 / 19.09 | 206.35 / 203.27 / 253.87 |
| index: keys of a faction | 0.05 / 0.05 / 0.11 | 0.07 / 0.07 / 0.09 | 0.27 / 0.27 / 0.35 |
| loop: centers within 1 m | 5.38 / 4.67 / 6.95 | not run | not run |
| loop: surfaces within 0.5 m | 6.67 / 7.67 / 7.86 | not run | not run |
| loop: keys of a faction | 1.37 / 1.34 / 1.84 | not run | not run |

Mixed sizes (one body in 1,000 has a radius of 5 to 20 m):

| Part | 10,000 bodies | 100,000 | 1,000,000 |
|---|---|---|---|
| grid: build | 0.22 / 0.22 / 0.25 | 0.83 / 0.83 / 0.94 | 4.03 / 4.02 / 4.86 |
| BVH: build | 0.38 / 0.38 / 0.42 | 1.16 / 1.16 / 1.24 | 8.84 / 8.82 / 9.45 |
| index: build | 0.21 / 0.21 / 0.23 | 1.17 / 1.17 / 1.23 | 4.99 / 4.96 / 5.48 |
| grid: centers within 1 m | 0.38 / 0.38 / 0.42 | 2.37 / 2.33 / 2.80 | 32.16 / 31.41 / 38.25 |
| BVH: surfaces within 0.5 m | 0.53 / 0.54 / 0.59 | 4.33 / 4.26 / 4.94 | 61.50 / 61.12 / 72.92 |
| BVH: first hit of a 50 m ray | 1.65 / 1.54 / 2.19 | 17.13 / 16.85 / 18.86 | 203.95 / 204.79 / 230.70 |
| index: keys of a faction | 0.05 / 0.05 / 0.08 | 0.07 / 0.07 / 0.14 | 0.24 / 0.24 / 0.45 |
| loop: centers within 1 m | 6.44 / 6.73 / 7.46 | not run | not run |
| loop: surfaces within 0.5 m | 7.41 / 7.69 / 7.90 | not run | not run |
| loop: keys of a faction | 1.54 / 1.50 / 1.84 | not run | not run |

Allocations: none in 20 rebuilds of all three views once warm, and a 50-tick game allocates as often with views as without (`tests/query_views_allocate_nothing.rs`, inside a rayon pool).

Tests: `tests/query_views_match_brute_force.rs` (each view against a loop, several seeds) `tests/query_views_in_ticks.rs` (threads, storage order, two servers, rollback) and `tests/world_limits.rs` (what is refused).

## 1. Core Idea: Query Accelerators (QAs)
A **QA** is a read-only structure (per tick) built from the **current** world buffer and consumed by systems to answer queries without per-entity searches/allocations.

Each QA implements:
- **Build/Update**: `build(view)` → produces a compact, immutable index for the tick.
- **Query (single & batch)**: `query(ctx, key)`, `batch_query(ctx, keys[])` (vectorized).
- **Pair enumeration (optional)**: `for_pairs(ctx, fun)` — emits candidate pairs once per tick (e.g., for collisions), so systems don’t repeat the same neighborhood query N times.

### Example QA Types
- **Uniform Spatial Grid (Cell List)** — near-neighbor queries; predictable, SIMD-friendly; the default for "what is near this thing".
- **Sweep-and-Prune (SAP)** — broadphase for AABBs; great when velocity is mostly axis-aligned / coherent.
- **BVH** — for sparse scenes/meshes; slower to build but tighter culling. Used for raycasts ("what does this ray hit") and for mixed-size objects, where a uniform grid is a poor fit. The engine answers both kinds of question without custom game code.
- **CSR Graph** — adjacency (social, nav, constraints).
- **Inverted Index / Radix Bins** — attributes & exact/range lookups (e.g., “Faction==Orc”, “Health<20%”).
- **Event Index** — per-tick append-only queues mapped to subscribers (topic → entity spans).

All QAs must be **deterministic**: fixed cell ordering, stable ID sorting, and canonical tie-breaks.

---

## 2. Schema-Driven Integration
Components opt into query “views”:
```yaml
Position:
  query_views:
    - type: spatial_grid
      key: position
      radius_hint: 2..64
Collision:
  query_views:
    - type: sweep_prune
      key: aabb
Faction:
  query_views:
    - type: inverted_index
      key: faction_id
```
The engine wires these to concrete QAs. At runtime, when a system requests a `QueryHandle<PositionNeighborhood>`, it receives the QA’s **read-only view** for the current tick.

---

## 3. Memory Model (No Hot-Path Allocations)
- **Double-buffered world + QA buffers** (`current` / `next`).
- **Scratch arenas per worker** for transient iterators.
- **SoA + CSR-style layouts**; all QA outputs are spans into preallocated blocks.
- **Overflow tracking** (no blocking allocs, used for tuning).

---

## 4. The Workhorse: Cell List + CSR Neighbor Graph
This avoids per-entity re-querying.

### Build Phase
1. Choose **cell size** ≈ max query radius.
2. Compute **cell key** (integer grids or Morton codes).
3. **Count pass** → number of occupants per cell.
4. **Prefix sum** → compute `cells_index[]` (cell → [begin,end)).
5. **Scatter pass** → write `entity_ids` contiguously per cell.
6. **Neighbor CSR** → for each cell, inspect 26 neighbors and fill adjacency (`nbr_offsets[]`, `nbr_ids[]`).

### System Usage
```cpp
for (auto batch : world.iter_archetype<Position, Velocity, Collision>()) {
  auto neigh = qa.neighbor_view();
  for (Entity e : batch.entities) {
    for (Entity n : neigh.span(e)) {
      // resolve interactions
    }
  }
}
```
Zero allocations; cache-friendly; deterministic.

---

## 5. Batch Queries & Tiling
To maximize SIMD and cache locality:
- **Cell-tiled iteration**: `world.iter_cells(view)` yields cell-local batches.
- **Batch query API**: `qa.batch_span(cell_id)` returns contiguous IDs.
- **for_pairs(cell_id, fun)**: process all pairs in a cell once (symmetric operations).

This reuses the query result per tile rather than per entity.

---

## 6. Updates & Mutability
- Archetypes are fixed (immutable composition).
- Movement changes component values only.
- **Rebuild QAs per tick (O(N))**, or **incremental updates** for smaller motions.
- Shard large worlds to update touched regions.

---

## 7. Other Query Accelerators
- **SAP**: Three sorted arrays (`minX`, `minY`, `minZ`); good for variable radius.
- **BVH**: LBVH via Morton codes; used for raycasts or sparse scenes.
- **Graph QA**: Maintain `adj_offsets[]`, `adj_ids[]`; O(1) neighbor access.
- **Inverted Index**: Map discrete attributes to `[begin,end)` spans.
- **Event Index**: Append-only topic queues cleared per tick.

---

## 8. Scheduling & Threads
1. Freeze `current` buffer.
2. Build/refresh QAs in parallel.
3. Run systems using **const views** + QAs.
4. Write to `next` buffer.

Each worker has isolated arenas; avoid false sharing and maintain cell affinity for cache reuse.

---

## 9. Determinism
- Fixed-point arithmetic everywhere possible; `f32` only at the GPU boundary.
- Stable entity ordering within cells.
- Canonical tie-breakers for sort collisions.
- No randomized hashing.

---

## 10. Minimal API Surface
### Engine Side
```cpp
register_query_view(Position, SpatialGrid{/*params*/});
register_query_view(Collision, SweepAndPrune{/*params*/});
register_query_view(Faction, InvertedIndex{/*params*/});
```

### System Side
```cpp
world.system<Position, Velocity, Collision>([&](SysCtx& ctx,
                                               Col<Position> pos,
                                               Col<Velocity> vel,
                                               Col<Collision> col) {
  auto grid = ctx.query<Position, SpatialGrid>();
  for (auto cell : grid.cells()) {
    grid.for_pairs(cell, [&](Entity a, Entity b){
      // collision or flocking
    });
  }
});
```

Per-entity query:
```cpp
for (Entity e : batch.entities) {
  for (Entity n : grid.neighbors(e)) { /* ... */ }
}
```

---

## 11. Preallocation Guidelines
| Structure | Initial Capacity | Notes |
|------------|------------------|-------|
| `cell_entities[]` | `ceil(N * (1 + ε))` | Per entity |
| `cells_index[]` | `num_cells + 1` | Prefix sum |
| `nbr_ids[]` | `N * k_avg` | Neighbor CSR |
| `SAP` | `N`, `N*k_axis` | Per axis overlap buffer |
| `CSR Graph` | Fixed edge count | Dynamic via rate limits |

---

## 12. Why This Meets Goals
| Goal | How Achieved |
|------|---------------|
| High-performance | Linear builds, contiguous memory, SIMD-ready, zero allocs |
| Cross-compatible | Pure data layouts; CPU/GPU portability |
| Simple & opinionated | Single uniform CSR/span model |
| Deterministic | Stable ordering, fixed-point math |
| Massive scale | Linear passes, sharded regions, double-buffering |
