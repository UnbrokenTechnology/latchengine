# Walking over steps

The Room preset uses the figure automatically with `room.walking_player(colour)?`. A client scene follows the real level boxes. Attach a shape to a moving capsule and the camera takes the height of the stair edges while the shape shifts a little with each step. Use `scene.weight_shift(key, false)` to disable the shift and synthetic beats. No markers on the stairs are required.

To use the default walking figure instead, give it the length from hip to ankle, in metres, and a shirt colour. The actor already has a [Body and Position](solid-level.md). Register it once.

```rust
let mut scene = Scene::new(24., 12., 24.)?;
scene.walker(player, 0.91, 0x00877e)?;
scene.follow(player);
scene.capture(game.simulation());
game.advance_with(elapsed, |_, state| scene.capture(state))?;
```

Repeat the last line each frame, including intermediate ticks. The runtime already captures when it owns the scene. Call `scene.mark_teleport(player)` before a warp. Sample `scene.walking_pose(player, alpha)` for custom art. The built-in figure uses a capsule torso, head, visor, two articulated legs and shoes. It faces travel. Its feet alternate on the actual treads. At speed it skips treads and may have both feet airborne.

Consume `scene.footfalls()` after capture. A contact contains the foot index and the sole centre in world metres. A missed plant means the pose could not reach a supported landing. A real landing has its own event. Use these for sound, dust or diagnostics. The queue is bounded to 16 events per tracked actor in aggregate. Restores drop queued events and suppress replay up to the last observed tick. Gameplay rules must run independently of this queue. See [the layer boundary](architecture-layers.md).

The existing `Scene::supported_height` callback still accepts two metres and returns metres. Its first argument now holds the client proposal instead of the previous physical height. Its second argument remains the exact physical centre. The default accepts the proposal. Use `|_, exact| exact` for the unfiltered camera and rigid attachments. The procedural leg solver operates on terrain independently. Explicit takeoff, fall and automatic return use the controller’s support and return facts.

## Building another view

`latch_render::walking::Terrain::new(boxes)` analyses a set of `LevelBox` values once. Share the result and rebuild it after edits. The default Scene reads the owned world. A streamed custom view can include copied terrain in the same list.

Keep a `Walker::default()` for a plain shape or a `Walker::with_legs(length)?` for a figure. For each new tick call `walker.advance(&terrain, bottom, travel)` with the physical centre minus half the shape height along Y. Pass `Travel::Supported` for ordinary support and verified edge travel, `Air` for actual takeoff or fall, and `Uncertain` when the contact reading disappears on an edge. Use `Warp` to discard history, or `Correction` to replace the previous sample without advancing the beat. Small corrections ease out vertical error. Horizontal corrections take effect immediately. For remote actors, sample the buffered path in tick order. Deliver effects only for new ticks.

At draw time, `walker.frame(&terrain, alpha)` gives the previous-to-current interpolation for alpha in 0 through 1. Add eye height to `eye_base`, a shape offset to `body_base`, or use the returned pose. No pitch or roll is added. The pose includes hip, knee, sole point, surface normal and lock state per leg. Scale feet and leg lengths to match the rig.

Detection requires at least three adjoining parallel treads, a lower approach and 25 cm of shared width. Supported depths are 12–80 cm and rises 3.5–30 cm. Each straight run has an uphill axis. Projecting position onto it makes lateral travel height-neutral. A spatial average over one depth rounds its ends. Isolated kerbs and ambiguous geometry use a critically damped height offset. Continuous sloped surfaces do not make a flight. The leg solver samples the centre and two ends of a narrow sole. It does not certify collision-free volume for arbitrary meshes.

## Replaying stairs without a display

Run from the workspace root with Rust, Python, Pillow and FFmpeg with libx264. The example uses Latch movement to write a tick trace and Latch walking to produce poses. The Python tool projects the poses in profile and renders a perspective view at eye height. Its rails are visual guides. It does not need a window or GPU.

```sh
cargo build --release -p latch_render --example stairs
tool=target/release/examples/stairs
"$tool" generate 18-30 turn 1.2 > steps.csv
"$tool" generate ramp turn 1.2 > ramp.csv
uv run --with pillow python crates/latch_render/examples/stairs/clip.py steps.csv turn.mp4 --ramp ramp.csv --mode turn --speed 1.2
"$tool" measure > metrics.csv 2> cost.csv
```

The clip shows a fixed pose following the raw trace, a glide using the ramp trace, and the procedural walker. The ramp generator matches the 18 cm by 30 cm flight. Omit `--ramp` to use a geometric line instead. Add `--still 130` with a PNG destination for a frame and a shoe detail. `--hz` defaults to 60. Modes up, down, stop, turn, diagonal and jump share a straight course. Turn pauses then reverses. Use numerical replay for flat, kerb, spiral and ramp. The eye comparison holds pitch fixed and changes yaw only with direction.

For another body version use `clip.py main/steps.csv comparison.mp4 --compare A/steps.csv --compare B/steps.csv --course 17-28 --mode up --speed 3`. Each column then uses its own trace and the same walker. The tool selects a straight ten-tread flight by rise and depth in centimetres, direction and speed. Use matching routes and tick zero. Shorter comparison recordings hold their last pose. The first recording determines duration.

The CSV header is `course,mode,speed,tick,x,y,z,support,tread,raw,vy,dx,dz,jump`. Additional columns are ignored. Positions are centre coordinates for a 1.8 m capsule in 100,000 units per metre. Ticks start at zero and are contiguous. An air reading with nonzero vertical speed or an explicit jump starts the airborne path. Zero vertical speed with no ground is uncertain. Other support names denote a supported sample. The Rust `poses` command takes file, course, mode, speed and display rate. Each frame contains xyz triples for raw bottom, eye base, hips, facing, two sets of hip/knee/sole, then two lock flags.

Metrics use display-frame second differences of eye height in m/s². Distances are maxima in centimetres. Lock drift tracks displacement from the first displayed locked sample. Lost probes, missed plants, unsupported frames outside jumps and the largest number of treads skipped between contacts are reported separately. The cost file lists actor count, Hz and median CPU microseconds per display frame over five repetitions including tick updates and interpolated poses. It excludes level construction, extraction and GPU work.
