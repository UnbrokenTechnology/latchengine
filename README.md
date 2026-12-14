# Latch Engine

Latch is a Rust game engine in development. Start with a player you can control and replay inputs with or without a display.

[Getting started](GETTING_STARTED.md) · [Principles for engine changes](docs/principles.md)

## Run the first room

Install current stable Rust and a native C toolchain. On Linux, also install pkg-config and the libudev development package. From the checkout root, run `cargo run`. The robot starts idle. Walk with Left/Right, the physical A/D keys, the left stick or the D-pad. The camera follows to both ends of the room. Jump input is recorded but has no effect yet. Close the window to exit.

```sh
cargo run -- --headless       # Play the original recording without a display
cargo run -- --verify         # Compare each tick with the desktop window
cargo test --workspace
cargo build --workspace --examples
```

The [game host](crates/latch_core/src/game.rs) runs the [scheduler](docs/system-scheduler.md) at exactly 16 ms per tick. Build a room in metres with [coloured shapes and a following camera](GETTING_STARTED.md#make-your-own-player). Jump physics, online play, packaging and hot reload are future work. The [architecture](docs/architecture.md) describes the broader design.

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
