# Start a 3D game with Latch

Use current stable Rust with Cargo and a C toolchain for native dependencies. On macOS, install the Xcode command line tools. On Debian or Ubuntu, install `pkg-config` and `libudev-dev` for gamepads. On Windows, use the MSVC Rust toolchain with C++ build tools. The desktop preview needs a display and a wgpu adapter. You can run the simulation headless.

## Try Sky Orchard

From the repository root, run `cargo run`. Move with the physical WASD positions, arrow keys, D-pad or left stick. Drag with the left or right mouse button or use the right stick to orbit. Connect a pad at any time. Losing focus releases the controls. Close the window to exit.

This first 3D platformer scene lets you walk on one flat terrace. The steps, floating islands and gems are scenery. Space and the south button record Jump. The demo has no gravity, solid platforms, jumping or collection yet.

- `cargo run -- --headless` runs the recorded walk for 16 simulated seconds and prints positions and tick costs.
- `cargo run -- --verify` compares each of 1,000 ticks with a windowed replay. Leave the window open until it closes automatically.
- `cargo test --workspace` runs the tests. `cargo build --workspace --examples` builds every example.

## Make your own player

Create a sibling project with `cargo new ../my-room`. From that project, run `cargo add latch_runtime --path ../latchengine/crates/latch_runtime`. Substitute your checkout directory for `latchengine` if needed. Replace `src/main.rs` with this program and run `cargo run`.

```rust
use latch_runtime::{Room, Shape};

fn main() -> latch_runtime::Result<()> {
    let mut room = Room::new(10.0, 8.0, 8.0)?;
    room.place((0.0, -0.25, 0.0), Shape::cuboid((10.0, 0.5, 8.0), 0x69db84))?;
    room.place((2.0, 0.6, -2.0), Shape::sphere(0.6, 0xff6945))?;
    room.walking_player(0xffad26)?;
    room.run()
}
```

Room dimensions are width, height and depth. Shape positions are centres. Y points up and the default camera looks toward negative Z. Use metres and colours in `0xRRGGBB`. The player starts at the origin and walks at up to 2.5 m/s within the room’s X and Z limits. The floor and sphere are visual.

Use `Shape::cylinder(radius, height, colour)` or `Shape::capsule(radius, total_height, colour)` for upright solids. Chain `.rotated(pitch, yaw, roll)` in degrees. For your own character, start with `let player = room.controlled_player()?;` and use `room.attach(player, offset, shape)?;`. See [Sky Orchard](crates/latch_runtime/src/first_room.rs) for limbs that swing with distance walked.

The camera follows automatically. Try `room.scene.camera.distance = 6.0;`, `room.scene.camera.orbit(30.0, 5.0);` or `room.scene.camera.vertical_fov = 55.0;`. Orbit adds degrees to the current angles. The sun, sky colour, ground tint, ambient strength, shadows and distance fog have defaults in [Lighting](crates/latch_render/src/camera.rs). For example, use `room.scene.lighting.fog_density = 0.0;` to clear the fog.

Position changes interpolate between ticks. New entities and restores snap. To teleport, queue `room.game.input(player, destination)` and call `room.scene.mark_teleport(player)` before that tick. Only the position enters the simulation. Use `Position::metres` and `Velocity::metres_per_second` for checked conversion to integer units.

## Use 2D as a locked plane

Add `room.lock_axis(latch_runtime::Axis::Z);` before running. The simulation keeps Z position and velocity at zero for the built-in components, including after contact corrections. This also points an orthographic camera down Z. Use X for a YZ plane or Y for a top view. The default walker moves in XZ, so a Z lock leaves horizontal movement.

Run `cargo run --example locked_station`. The [station](crates/latch_runtime/examples/station/mod.rs) uses the same depth buffer, mesh batches and culling as the orchard. Static artwork can sit at different depths behind the locked player.

## Bind and replay actions

Import `Action`, `KeyCode` and `Button` from `latch_runtime`. Before running, use `room.controls.bind_key(Action::Jump, KeyCode::KeyJ);` or `room.controls.bind_button(Action::Jump, Button::East);`. Each replaces that action’s bindings on one device type. Key names refer to physical positions on a US keyboard.

Both sticks have a radial 18% dead zone. Movement is resolved against camera yaw before the tick. Each four-byte `Actions` record contains signed world directions `move_x` and `move_z` (−127 to 127) and button flags for `held`, `pressed` and `released`. Diagonal speed is capped. A tap between ticks keeps both edges. Repeated same-kind edges in one tick share a bit. Playback never needs the original camera orientation. Earlier one-axis recordings use a different component schema.

Use `let recording = room.run_recorded()?;` to keep the records in memory until the window closes. For a fresh copy of the same room, keep the key returned by `let player = room.walking_player(0x60f4cb)?;`. Queue each record with `room.game.inputs_at(tick)?.set(player, actions);` starting at tick zero. Queued records take priority over devices. Call `room.game.step()?` per tick without a display, or `room.replay_windowed(recording.len())?` for a bounded window replay.

## Walk on a solid level

See [solid levels](docs/solid-level.md) for boxes, ramps, spheres and upright capsules. Run `cargo run --release -p latch_core --example solid_level` to follow a character across two floor tiles, up a ramp and onto a lower platform without a window.

## Drive the host yourself

Use `latch_core` directly for a display-free dependency. Call `game.step()?` for one tick or feed elapsed time once per frame to `game.advance(elapsed)?`. The first tick is zero. A local frame accepts up to 192 ms of total backlog, enough to recover a short hitch in three batches of four ticks. It runs at most four ticks and carries up to eight forward. Additional wall time counts as a pause. Tick IDs and queued inputs stay intact. A network client would need to resync with its authority after a long pause. The interpolation fraction stays between zero and one.

`game.timing()` reports the median, p95, p99 and worst tick over the last 256 samples, plus whole ticks still due and cumulative paused time in `paused`. This measures simulation work. Rendering, observer callbacks and waiting for display refresh are outside that measurement.

Use `game.advance_with` to observe every completed tick, including catch-up ticks. Save with `game.simulation().save()`. After `game.restore(&snapshot)?`, queue recorded inputs again starting at `game.next_tick()`. Restore clears frame debt, pending inputs and timing history.

For custom rules, use [the scheduler](docs/system-scheduler.md) and wrap your simulation with `Game::from_simulation`. The standard movement system is available as `latch_core::game::movement()`. Define custom plain-data components without padding using `define_component!(Score, "my_room.Score")`. The registered name determines the component ID across processes. Keep the name stable. Conflicting IDs, types or layouts fail at registration. Explicit IDs remain available for existing schemas.

## Check the view

Run `cargo run --release --example room_view -- view3d-images bench` to measure 10,000 moving bodies with shadows off and on. Frame times include one tick, culling, upload, drawing and GPU completion. They exclude display refresh. Replace `bench` with `pictures` or `video` to save five PNGs or a ten-second orbit from recorded inputs. Omit the final mode to do all three. Captures require ffmpeg with libx264.

## Other examples

Run `cargo run --example poc3_typescript_logic` for QuickJS or `cargo run --example poc3_wasm_zero_copy` for a guest WASM loop. Both examples copy data. They demonstrate the current ECS API and do not compile TypeScript. For a headless collision example, run `cargo run --example poc4_falling_sand -- --headless 180`.
