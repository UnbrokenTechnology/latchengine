# Start a game with Latch

Use current stable Rust with Cargo and a C toolchain for native dependencies. On macOS, install the Xcode command line tools. On Windows, use the MSVC Rust toolchain with C++ build tools. The desktop preview needs a display and a wgpu adapter. You can run the simulation headless.

## Try the first room

From the repository root, run `cargo run`. The player starts in the center, moves right and reverses after 100 ticks. Its motion comes from a short input recording. Close the window to exit.

- `cargo run -- --headless` prints player positions, 16 seconds of simulated time and tick costs. It runs as fast as the machine allows.
- `cargo run -- --verify` plays the same 1,000 ticks headless and in a window. Leave the window open until it closes automatically and reports that all hashes matched.
- `cargo test --workspace` runs the tests. `cargo build --workspace --examples` builds every example.

## Make your own player

Create a sibling project with `cargo new ../my-room`. From that project, run `cargo add latch_runtime --path ../latchengine/crates/latch_runtime`. Substitute your checkout directory for `latchengine` if needed. Replace `src/main.rs` with this program and run `cargo run`.

```rust
use latch_runtime::{run, Game, Key, Velocity};

fn main() -> latch_runtime::Result<()> {
    let mut game = Game::new();
    let player = Key(1);
    game.spawn_mover(player, Velocity::new(4_000, 0, 0))?;
    run(game, player)
}
```

The key names an entity across ticks and replays. Velocity is displacement per tick along x, y and z. One unit is 10 micrometers, so this player moves four centimeters per tick. The preview wraps the drawing at the window edges. Simulation coordinates keep advancing until they reach the integer limit.

To reverse at tick 100, insert `game.inputs_at(100)?.set(player, Velocity::new(-4_000, 0, 0));` before `run`. For the next tick use `game.input(player, velocity)`. Each value stays in effect until replaced. For the same tick, entity and component, the last value wins.

## Drive the host yourself

Use `latch_core` directly for a display-free dependency. Call `game.step()?` for one tick or feed elapsed time once per frame to `game.advance(elapsed)?`. The first tick is zero. A frame runs at most four ticks and carries the rest forward. The interpolation fraction stays between zero and one.

`game.timing()` reports the median, p95, p99 and worst tick over the last 256 samples, plus whole ticks still due. This measures simulation work. Rendering, observer callbacks and waiting for display refresh are outside that measurement.

Use `game.advance_with` to observe every completed tick, including catch-up ticks. Save with `game.simulation().save()`. After `game.restore(&snapshot)?`, queue recorded inputs again starting at `game.next_tick()`. Restore clears frame debt, pending inputs and timing history.

For custom rules, use [the scheduler](docs/system-scheduler.md) and wrap your simulation with `Game::from_simulation`. The standard movement system is available as `latch_core::game::movement()`. Define custom plain-data components without padding using `define_component!(Score, "my_room.Score")`. The registered name determines the component ID across processes. Keep the name stable. Conflicting IDs, types or layouts fail at registration. Explicit IDs remain available for existing schemas.

## Other examples

Run `cargo run --example poc3_typescript_logic` for QuickJS or `cargo run --example poc3_wasm_zero_copy` for a guest WASM loop. Both examples copy data. They demonstrate the current ECS API and do not compile TypeScript. For a headless collision example, run `cargo run --example poc4_falling_sand -- --headless 180`.
