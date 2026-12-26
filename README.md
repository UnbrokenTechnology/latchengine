# Latch Engine

Latch is a 3D game engine in Rust. Build a scene in meters, walk through it with a following camera and replay the same world-space inputs without a display. For a side view, lock one simulation axis and use the same 3D meshes with an orthographic camera.

[Getting started](GETTING_STARTED.md) · [Principles for engine changes](docs/principles.md)

## Walk through Sky Orchard

Install stable Rust and a native C toolchain. Linux also needs pkg-config and development packages for libudev and ALSA. From the repository root run `cargo run`.

Walk with WASD, the arrows, the left stick or the D-pad. Drag the mouse or use the right stick to orbit. Press Space or the south button to jump. Hold for height. Cross the two gaps, climb the ramp and stairs and walk under the low canopy. The green robot uses the same [character controller](GETTING_STARTED.md#control-a-character) as the player. Collect the three gold cubes to raise the [score](GETTING_STARTED.md#show-a-score-and-respond-to-events). Listen for the difference between a short hop and a hard landing.

```sh
cargo run -- --headless         # Play 1,000 recorded ticks without a display
cargo run -- --verify           # Compare every tick to a windowed replay
cargo run --example locked_station
cargo test --workspace
cargo build --workspace --examples
```

The [game host](crates/latch_core/src/game.rs) runs the [scheduler](docs/system-scheduler.md) at exactly 16 ms per tick. [Start a 3D scene](GETTING_STARTED.md#make-your-own-player) with a player, sun, sky and ground light, shadows and fog. Drive the same character with [local controls, AI, a script, a recording or incoming bytes](GETTING_STARTED.md#give-a-character-a-goal). See the [current layers](docs/architecture-layers.md), [longer-term architecture](docs/architecture.md) and [design status](docs/design-status.md) (what is built, decided, an idea or open). To measure a change, see [benchmarks](docs/benchmarks.md).

## License

**Latch Engine License v1.0** - Source-available, non-redistributable

- ✅ **Free to use** for game development (personal or commercial)
- ✅ **Free to study** the source code
- ✅ **Your games are yours** - distribute under any license, no royalties
- ✅ **Runtime redistribution allowed** when bundled with your game
- ❌ **Engine redistribution prohibited** - download from official sources only

See [LICENSE.md](LICENSE.md) for full terms.

### Why This License?

This ensures:
- All users get the latest version from official channels
- Future monetization options remain open (e.g., premium features, hosted services)
- No fragmentation from competing forks
- Your games remain 100% yours with zero restrictions
