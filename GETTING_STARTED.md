# Start a game with Latch

Use current stable Rust with Cargo and a C toolchain for native dependencies. On macOS, install the Xcode command line tools. On Debian or Ubuntu, install `pkg-config` and `libudev-dev` for gamepads. On Windows, use the MSVC Rust toolchain with C++ build tools. The desktop preview needs a display and a wgpu adapter. You can run the simulation headless.

## Try the first room

From the repository root, run `cargo run`. The robot starts idle. Walk with Left/Right, the physical A/D positions, the D-pad or the left stick. Connect a pad at any time. Losing focus releases all controls. Space, the W position, Up and the south button send Jump. Jump has no effect on movement yet. Close the window to exit.

- `cargo run -- --headless` plays the original recording and prints player positions, 16 seconds of simulated time and tick costs. It runs as fast as the machine allows.
- `cargo run -- --verify` plays the same 1,000 ticks headless and in a window. Leave the window open until it closes automatically and reports that all hashes matched.
- `cargo test --workspace` runs the tests. `cargo build --workspace --examples` builds every example.

## Make your own player

Create a sibling project with `cargo new ../my-room`. From that project, run `cargo add latch_runtime --path ../latchengine/crates/latch_runtime`. Substitute your checkout directory for `latchengine` if needed. Replace `src/main.rs` with this program and run `cargo run`.

```rust
use latch_runtime::Room;

fn main() -> latch_runtime::Result<()> {
    let mut room = Room::new(12.0, 4.5)?;
    room.rectangle((0.0, -0.42), (12.0, 0.2), 0xffb566)?;
    room.walking_player(0x60f4cb)?;
    room.run()
}
```

The player walks at up to 2.5 metres per second and stops at the room edges. The floor is artwork. Draw in order with `room.rectangle(centre, size, colour)` and `room.circle(centre, radius, colour)`. Use metres, positive y up and colours in `0xRRGGBB`. See [the station](crates/latch_runtime/src/first_room.rs) for attached artwork and scripted movement with `room.player(velocity, colour)`.

The camera follows within an 8 by 4.5 metre view, scaled down to fit smaller rooms. Extra space becomes dark bars. Position changes interpolate between ticks, including corrections and large moves. New entities and restores snap. For a teleport, queue the new position with `room.game.input(player, destination)` and call `room.scene.mark_teleport(player)` before that tick. Only the position enters the simulation.

Use `Position::metres` and `Velocity::metres_per_second` for checked conversion to integer coordinates and displacement per tick. Halfway values round away from zero.

## Bind and replay actions

Import `Action`, `KeyCode` and `Button` from `latch_runtime`. Before running, use `room.controls.bind_key(Action::Jump, KeyCode::KeyJ);` or `room.controls.bind_button(Action::Jump, Button::East);`. Each replaces that action’s bindings on one device type. Key names refer to physical positions on a US keyboard.

The left stick ignores the central 18% and scales the rest to full speed. Each tick carries four bytes of `Actions`. Read `move_x` (−127 to 127), `held`, `pressed` and `released`. A tap between ticks sets both edges on the next tick. Repeated transitions of the same kind within one tick share a bit.

Use `let recording = room.run_recorded()?;` to keep the records in memory until the window closes. For a fresh copy of the same room, keep the key returned by `let player = room.walking_player(0x60f4cb)?;`. Queue each record with `room.game.inputs_at(tick)?.set(player, actions);` starting at tick zero. Queued records take priority over devices. Call `room.game.step()?` per tick without a display, or `room.replay_windowed(recording.len())?` for a bounded window replay.

## Drive the host yourself

Use `latch_core` directly for a display-free dependency. Call `game.step()?` for one tick or feed elapsed time once per frame to `game.advance(elapsed)?`. The first tick is zero. A local frame accepts up to 192 ms of total backlog, enough to recover a short hitch in three batches of four ticks. It runs at most four ticks and carries up to eight forward. Additional wall time counts as a pause. Tick IDs and queued inputs stay intact. A network client would need to resync with its authority after a long pause. The interpolation fraction stays between zero and one.

`game.timing()` reports the median, p95, p99 and worst tick over the last 256 samples, plus whole ticks still due and cumulative paused time in `paused`. This measures simulation work. Rendering, observer callbacks and waiting for display refresh are outside that measurement.

Use `game.advance_with` to observe every completed tick, including catch-up ticks. Save with `game.simulation().save()`. After `game.restore(&snapshot)?`, queue recorded inputs again starting at `game.next_tick()`. Restore clears frame debt, pending inputs and timing history.

For custom rules, use [the scheduler](docs/system-scheduler.md) and wrap your simulation with `Game::from_simulation`. The standard movement system is available as `latch_core::game::movement()`. Define custom plain-data components without padding using `define_component!(Score, "my_room.Score")`. The registered name determines the component ID across processes. Keep the name stable. Conflicting IDs, types or layouts fail at registration. Explicit IDs remain available for existing schemas.

## Check the view

Run `cargo run --release --example room_view` to measure 10,000 movers on a GPU without opening a window. Append `-- view-images` to save four PNGs with ffmpeg and compare the room against headless replay. The frame times include GPU completion and exclude display refresh.

## Other examples

Run `cargo run --example poc3_typescript_logic` for QuickJS or `cargo run --example poc3_wasm_zero_copy` for a guest WASM loop. Both examples copy data. They demonstrate the current ECS API and do not compile TypeScript. For a headless collision example, run `cargo run --example poc4_falling_sand -- --headless 180`.
