# Start a 3D game with Latch

Use current stable Rust with Cargo and a C toolchain for native dependencies. On macOS, install the Xcode command line tools. On Debian or Ubuntu, install `pkg-config`, `libudev-dev` for gamepads and `libasound2-dev` for audio. On Windows, use the MSVC Rust toolchain with C++ build tools. The desktop preview needs a display and a wgpu adapter. You can run the simulation headless.

## Try Sky Orchard

From the repository root, run `cargo run`. Move with the physical WASD positions, arrow keys, D-pad or left stick. Drag with the left or right mouse button or use the right stick to orbit. Connect a pad at any time. Losing focus releases the controls. Close the window to exit.

Head right across the islands. The orchard robots can run at 6 m/s. Jump with Space or the south button. At full speed take off about a meter before the first edge and hold through the climb. Press again just before landing to jump across the next one. Continue up the ramp and steps and walk under the low canopy. Miss a platform and you return to the start. The green orchard keeper jumps under AI control. Collect three gold cubes. You keep the points if you fall.

- `cargo run -- --headless` runs the recorded course for 16 simulated seconds and prints positions and tick costs.
- `cargo run -- --verify` compares each of 1,000 ticks with a windowed replay. Leave the window open until it closes automatically.
- `cargo test --workspace` runs the tests. `cargo build --workspace --examples` builds every example.

## Make your own player

Create a sibling project with `cargo new ../my-room`. From that project, run `cargo add latch_runtime --path ../latchengine/crates/latch_runtime`. Substitute your checkout directory for `latchengine` if needed. Replace `src/main.rs` with this program and run `cargo run`.

```rust
use latch_runtime::{Room, Shape};

fn main() -> latch_runtime::Result<()> {
    let mut room = Room::new(10.0, 8.0, 8.0)?;
    room.platform((0.0, -0.25, 0.0), (10.0, 0.5, 8.0), 0x69db84)?;
    room.place((2.0, 0.6, -2.0), Shape::sphere(0.6, 0xff6945))?;
    room.walking_player(0xffad26)?;
    room.run()
}
```

Room dimensions are width, height and depth. Shape positions are centers. Y points up and the default camera looks toward negative Z. Use meters and colors in `0xRRGGBB`. The player starts with feet at the origin. Use `platform` for a visible solid box and `place` for scenery such as the sphere. The room dimensions create no invisible floor or walls.

Use `Shape::cylinder(radius, height, color)` or `Shape::capsule(radius, total_height, color)` for upright solids. Chain `.rotated(pitch, yaw, roll)` in degrees. For your own character, start with `let player = room.controlled_player()?;` and use `room.client.attach(player, offset, shape)?;`. See [Sky Orchard](crates/latch_runtime/demo/orchard.rs) for limbs that swing with distance walked.

The camera follows automatically. Try `room.client.scene.camera.distance = 6.0;`, `room.client.scene.camera.orbit(30.0, 5.0);` or `room.client.scene.camera.vertical_fov = 55.0;`. Orbit adds degrees to the current angles. The sun, sky color, ground tint, ambient strength, shadows and distance fog have defaults in [Lighting](crates/latch_render/src/camera.rs). For example, use `room.client.scene.lighting.fog_density = 0.0;` to clear the fog.

Position changes interpolate between ticks. The scene follows the edges of regular steps and eases over curbs. The camera stays independent of the weight shift. The default walking player plants its feet on real surfaces. See [walking over steps](docs/walking.md). A jump or real fall uses the exact height. The supported height rule receives a proposed height and the exact center height in meters. Replace the rule with `room.client.scene.supported_height = |_, exact| exact;` to disable it. New entities and restores snap. To teleport, queue `room.client.game.input(player, destination)` and call `room.client.scene.mark_teleport(player)` before that tick. Only the position enters the simulation. Use `Position::meters` and `Velocity::meters_per_second` for checked conversion to integer units.

## Show a score and respond to events

Replace the `walking_player` line in the starter with these three lines.

```rust
let player = room.walking_player(0xffad26)?;
room.client.show_score(player);
room.client.pickup((2., 1., 0.))?;
```

At tick start the closest eligible actor within 0.9 m wins, with the lowest key breaking ties. The item disappears and the winner keeps the points in a saved `Score`. Read it with `game.simulation().score(player)`. Try `room.client.pickup_worth((3., 1., 0.), 5)?` for a five-point item. The followed player sees `+5` and everyone hears its positional sound.

Room players start with a score. A regular AI character can opt in at spawn with `settings.at(position)?.with(Score::default())`. Use the same line for a remote player built from parts. Swapping input sources keeps the score and eligibility. A game rule that declares `.writes::<Score>()` can call `rows.write::<Score>()?[row].add(5)`. Keep the player entity when streaming out the scenery.

Call `show_score` for each player, or `room.client.show_score_named(player, "Mango")` for a custom label. Labels at one anchor stack. Use `Cue::pickup().message(format!("+{}", pickup.points)).tell_everybody()` in a handler for a public reward. A game-defined event can implement `Event::subject` to direct notices and sound to an actor other than its emitter.

Walking characters make quiet positional footsteps automatically. To replace the sound use `room.client.cues.on::<Footfall>(|_| Cue::sound(Tone::new(180, 60, 65)))`. To turn it off use `room.client.cues.silence::<Footfall>()`. Import `Footfall`, `Cue` and `Tone` from `latch_runtime`.

The client also responds to pickup, takeoff, landing and return. Use `room.client.cues.silence::<latch_runtime::Jumped>()` to mute one kind or change `room.client.cues.volumes.effects`. For your own facts, define a small type with a unique stable name and emit it from a system after changing the reward in simulation state.

```rust
use latch_runtime::{Cue, Event, Tone};
#[derive(Clone, Copy)]
struct Finished;
impl Event for Finished { const KIND: &'static str = "race.finished"; }
// In a system's row loop when the racer finishes
// rows.emit(i, Finished)?;
room.client.cues.on::<Finished>(|_| Cue::sound(Tone::PICKUP).message("Finish!"));
```

For other labels, push a `Label::new(Anchor::TopRight, "Lap")` or `Label::bound(Anchor::TopRight, "Tick ", |s| s.tick_number())` into `room.client.scene.hud.labels`. The last simultaneous notice occupies bottom center for 40 ticks. The bundled [Atkinson Hyperlegible Bold](https://github.com/google/fonts/tree/main/ofl/atkinsonhyperlegible) covers Latin text including English, Spanish, French and German. Keep the [OFL license](crates/latch_render/font/OFL.txt) with distributions. Unsupported characters display as `?`. Labels use a single line without complex shaping.

The default synthesizer uses the followed actor as the listener and the view heading for stereo pan. It samples positions when a sound starts. It mixes up to 16 voices with four normal copies per tone. Up to four local sounds can borrow slots that gameplay sounds can reclaim. A worker checks the default output once a second, retries after loss and starts a new stream with an empty queue. Supply a nonblocking `Output` with `room.client.cues.output(backend)` to record or replace playback. Headless simulation needs no audio device.

## Control a character

`Game::new()` runs the controller before solid movement. Use `game.spawn_character(key, center)?` for the default capsule, or `game.spawn(key, settings.at(center)?)?` for your own [settings](crates/latch_core/src/character.rs). In a room use `room.controlled_player_at(center, settings)?` for a custom local actor. Positions are capsule centers. For jump permission and walking animation use `Body::is_supported()`. It includes assisted stair edges where `ground()` has no walkable normal. The default radius is 0.32 m and total height is 1.8 m.

- Run at 4 m/s. Ground acceleration and braking are 32 and 40 m/s². In air they are 14 and 8 m/s². Step up to 0.30 m and fall at most 24 m/s.
- Aim for a 1.5 m jump in 0.4 s. Durations round to the nearest 16 ms tick. Integer gravity gives 1.5015 m in 25 ticks. Releasing shortens only the controller’s own jump, once. A tap rises about 0.36 m even when buffered. A pad launch from the floor takes priority over jump and uses up ground grace. The fall limit also applies to deliberate dives.
- Coyote time covers the next six decisions after losing support (96 ms). An early request can wait eight more decisions (128 ms). The first eligible tick consumes the request and grace together. Holding through landing never repeats. A fresh request requires an intervening tick without a takeoff request.
- Set `return_below: Some(-5.)` to return to the spawn point if the center falls below world Y of −5 m. This is optional and off by default.

For a double jump, build a system with the public motor and allow one air jump.

```rust
let double_jump = character::controller_with(|motor, goal, grounded, state, velocity| {
    motor.drive(goal, grounded, state, velocity, 1);
});
let schedule = Schedule::build(vec![double_jump, level::movement()])?;
```

Include `character::return_after_fall()` first if the course uses it. For different rules call `Motor::drive` from your own system. See the [working example](crates/latch_core/tests/character.rs).

## Use 2D as a locked plane

Add `room.lock_axis(latch_runtime::Axis::Z);` before running. The simulation keeps Z position and velocity at zero for the built-in components, including after contact corrections. This also points an orthographic camera down Z. Use X for a YZ plane or Y for a top view. A Z lock leaves horizontal movement and jumping.

Run `cargo run --example locked_station`. The [station](crates/latch_runtime/examples/station/mod.rs) uses the same depth buffer, mesh batches and culling as the orchard. Static artwork can sit at different depths behind the locked player.

## Give a character a goal

The starter builds a [Client](crates/latch_runtime/src/client.rs) for you. Keep the key returned by `room.walking_player(...)?`. Its first local layout is available through `room.client.devices.controls(0)`. Rebind with `room.client.devices.controls(0).bind_key(Binding::Jump, KeyCode::KeyJ);`. Physical key positions follow the US layout. Both sticks have an 18% radial dead zone. Camera orbit stays local.

Each tick the client resolves movement into a world-space `Locomotion` goal. The three wire bytes carry signed X and Z strengths and a jump request. A tap requests takeoff once. Continued ascent is a separate goal. Send `Jump::TAKE_OFF_AND_SUSTAIN` on the first tick of a held jump and `Jump::SUSTAIN` while it continues. Release with `Jump::NONE`. A tap is `Jump::TAKE_OFF`.

A second actor can have its own speed, radius and source. Inside the starter, import `latch_runtime::*` and add this before `room.run()`.

```rust
let bot = Key(20);
let client = &mut room.client;
let settings = CharacterSettings { speed: 1.5, radius: 0.3, height: 1., ..Default::default() };
client.game.spawn(bot, settings.at(Position::meters(-2., 0.5, -1.)?)?)?;
client.attach(bot, (0., 0., 0.), Shape::capsule(0.3, 1., 0x6355ee))?;
client.sources.possess(bot, ai(|actor, state| {
    let p = state.get::<Position>(actor).unwrap();
    Locomotion::walking(if p.x < 0 { 127 } else { 0 }, 0)
}));
```

To replace the AI at tick 120 with a second keyboard layout, add the following. The first player keeps the default keys.

```rust
let mut keys = Controls::keyboard();
keys.bind_key(Binding::MoveLeft, KeyCode::KeyJ);
keys.bind_key(Binding::MoveRight, KeyCode::KeyL);
client.sources.possess_at(120, bot, client.devices.add(keys));
```

Only one source owns an actor's intent type. `possess` replaces it for the next sample. Scheduled changes apply just before sampling and the last assignment at a given tick wins. `client.sources.release::<Locomotion>(bot)` makes the actor idle. Missing packets and gaps in a `Timeline` also produce the default for that tick. An explicit `game.inputs_at(tick)?.set(actor, goal)` overrides a managed source once. Plain core component writes persist when no router manages them.

## Add a game verb

Add `latch_core` as a path dependency. Define a padding-free component with a stable name and a neutral default. Spawn the actor with `Walker::default().at(position).with(Cast::default())`. Include a system that reads `Cast` in your schedule. Only the source should write the intent component.

```rust
#[repr(transparent)]
#[derive(Clone, Copy, Default)]
struct Cast(u8);
latch_core::define_component!(Cast, "orchard.Cast");
impl latch_runtime::Intent for Cast {}
```

For a custom key, use `client.sources.possess(actor, client.devices.bind(KeyCode::KeyQ, Cast(2)));`. This requests the goal on each active tick, including a tap between ticks. It runs alongside locomotion. The [complete Cast test](crates/latch_runtime/tests/custom_intent.rs) runs this alongside AI movement and replays from a snapshot. Implement `WireIntent::decode` to accept your own validated packet format.

## Replay and restore

Record with `let tape = room.client.sources.record::<Locomotion>(player);` before launching. Keep the handle after the window closes. In a fresh copy of the game, use `client.sources.possess(player, tape);`. Recordings use absolute ticks and include the resolved result of possession changes. `room.run()` plays on a server thread ([embedded server](docs/embedded-server.md)), so what an AI closure captures must be `Send + Sync`: use `Arc`, not `Rc`. Step with `client.sources.step(&mut client.game)?` headless or `client.advance(elapsed, |_, state| {})?` for a view. The headless parts live in `latch_net::intents`, `latch_net::server` and `latch_core::character`.

Use deterministic AI callbacks that read the pre-tick simulation. Keep any evolving AI memory in components. After restoring a snapshot, install recorded sources on a fresh `Sources` for replay. Source assignments, camera and incoming packets stay outside the simulation. See the [layer rules](docs/architecture-layers.md), [five-source test](crates/latch_runtime/tests/intent_sources.rs) and [orchard assembled without Room](crates/latch_runtime/demo/orchard.rs).

Use `cargo run -- --verify 30`, `60` or `144` to feed fixed frame durations to a real window. Use `cargo run --release --example intent_cost` for 10,000 AI actors.

## Walk on a solid level

See [solid levels](docs/solid-level.md) for boxes, ramps, spheres and upright capsules. Run `cargo run --release -p latch_core --example solid_level` to follow a character across two floor tiles, up a ramp and onto a lower platform without a window.

## Ask what is near and what a ray hits

Declare the view, then ask it. Nothing needs registering for places and bodies. Name each kind of looking and how far it goes at most.

```rust
use latch_core::{define_range, distance, ecs::query::{Bvh, Ray, SpatialGrid}};

define_range!(Hearing, 20 METERS);
define_range!(Sight, 50 METERS);

System::new("look")
    .reads::<Position>()
    .writes::<Seen>()
    .queries::<Position, SpatialGrid>()
    .queries::<Position, Bvh>()
    .each(|chunk| {
        let grid = chunk.query::<Position, SpatialGrid>()?;
        let bvh = chunk.query::<Position, Bvh>()?;
        // grid.for_each_near(place, Hearing::full(), |near| ...);              centers within 20 m
        // grid.for_each_near(place, distance!(Hearing, 3 METERS), |near| ...); centers within 3 m
        // grid.for_each_near(place, Hearing::up_to(units), |near| ...);        from game data, at most 20 m
        // bvh.first_hit(&Ray::within::<Sight>(from, to));                      Option<RayHit>
        Ok(())
    })
```

A range beyond 60 m does not compile until the game [states the limits of its world](docs/border-exchange.md#the-margin). Put such a system before the ones that move things. More: [query views](docs/query_accelerator_design.md#0-what-is-built).

## Drive the host yourself

Use `latch_core` directly for a display-free dependency. Call `game.step()?` for one tick or feed elapsed time once per frame to `game.advance(elapsed)?`. The first tick is zero. A local frame accepts up to 192 ms of total backlog, enough to recover a short hitch in three batches of four ticks. It runs at most four ticks and carries up to eight forward. Additional wall time counts as a pause. Tick IDs and queued inputs stay intact. A network client would need to resync with its authority after a long pause. The interpolation fraction stays between zero and one.

`game.timing()` reports the median, p95, p99 and worst tick over the last 256 samples, plus whole ticks still due and cumulative paused time in `paused`. This measures simulation work. Rendering, observer callbacks and waiting for display refresh are outside that measurement.

Use `game.advance_with` to observe every completed tick, including catch-up ticks. Save with `game.simulation().save()`. After `game.restore(&snapshot)?`, queue recorded inputs again starting at `game.next_tick()`. Restore clears frame debt, pending inputs and timing history.

For custom rules, use [the scheduler](docs/system-scheduler.md) and wrap your simulation with `Game::from_simulation`. Use `latch_core::level::movement()` for solid levels or `latch_core::game::movement()` for free motion. Define custom plain-data components with their fields: `define_component!(Score { points, streak }, "my_room.Score")`. The compiler refuses padding and forgotten fields. A component without the field list cannot be saved to bytes. If a saved component changes, see [when a component changes](docs/system-scheduler.md#when-a-component-changes). The registered name determines the component ID across processes. Keep the name stable. Conflicting IDs, types or layouts fail at registration. Explicit IDs remain available for existing schemas.

## Check the view

Run `cargo run --release --example room_view -- view3d-images bench` to measure 10,000 moving bodies with shadows off and on. Frame times include one tick, culling, upload, drawing and GPU completion. They exclude display refresh. Replace `bench` with `pictures` or `video` to save five PNGs or a ten-second orbit from recorded inputs. Omit the final mode to do all three. Captures require ffmpeg with libx264.

## Other examples

Run `cargo run --example poc3_typescript_logic` for QuickJS or `cargo run --example poc3_wasm_zero_copy` for a guest WASM loop. Both examples copy data. They demonstrate the current ECS API and do not compile TypeScript. For a headless collision example, run `cargo run --example poc4_falling_sand -- --headless 180`.
