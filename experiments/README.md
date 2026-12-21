# Experiments

Measurement programs written during the December 2026 design review. They are not part of the engine and not members of the workspace: each folder is its own Cargo project (`[workspace]` in its manifest) and the two engine benchmarks pin `latch_core` to the commit they measured. The FFI experiment runs independently. Nothing here is maintained; reuse the ideas, not the code.

| Folder | What it measures | Built against | Related |
|---|---|---|---|
| [`headless-bench/`](headless-bench/) | The poc2 (no interaction) and poc4 (falling sand) systems without rendering: ms per tick, collision cost, peak memory. The systems are copied from `crates/latch_runtime/examples/poc2_moving_triangles.rs` and `poc4_falling_sand.rs` at that commit. | `222c6ea` (Dec 8 2026) | [#16](https://github.com/UnbrokenTechnology/latchengine/issues/16), [#17](https://github.com/UnbrokenTechnology/latchengine/issues/17) (this is not the Post 4 harness; that one was never pushed and no longer exists) |
| [`resolver-access-bench/`](resolver-access-bench/) | Memory access of the four collision-resolver layouts compared for issue #8 (in-place with the old `RelationBuffer`, compact CSR, page-local tiles, region buffer). Same integer kernel for each, so only memory access differs. | `4e9294c` (Dec 11 2026) | [#8](https://github.com/UnbrokenTechnology/latchengine/issues/8), [PR #42](https://github.com/UnbrokenTechnology/latchengine/pull/42); the region resolver that won lives in `crates/latch_core/src/collision/` and `crates/latch_core/examples/region_resolver_bench.rs` |
| [`csharp-ffi/`](csharp-ffi/) | Calling between a Rust engine and C# game logic (.NET 10 Native AOT), per entity and per page of a double-buffered column, in both directions (Rust exe loads C#, C# exe links Rust). | stand-alone (no `latch_core`) | [#20](https://github.com/UnbrokenTechnology/latchengine/issues/20); which scripting language comes first is open ([Scripting Model](../.github/copilot-instructions.md#scripting-model)) |

## Running

```sh
cd experiments/headless-bench && cargo run --release -- nointeract 5000000 60
cargo run --release -- sand 100000 60 pile 10 60     # N, ticks, scene, solver iterations, time budget (s)
cd ../resolver-access-bench && cargo run --release -- 100000   # grain count; "notoday" skips the slow variant
```

`csharp-ffi`: build `engine` first (`cargo build --release`), then publish `logic` with the .NET 10 SDK (`dotnet publish -r osx-arm64`, shared for `host`, `-p:NativeLib=Static` for `hoststatic`). `host` takes the path of `gamelogic.dylib` as its argument; `hoststatic` reads `NATIVEAOT_DIR` and `LOGIC_STATIC_DIR` (see its `build.rs`); `csexe` links `../engine/target/release/libengine.a`. The static link is macOS arm64 only and lists the runtime archives by hand.

## Provenance

Recovered on Dec 17 2026 from local working directories. The Rust sources are unchanged apart from one comment; the manifests now use a pinned git dependency instead of local paths, and `hoststatic/build.rs` reads two environment variables instead of local paths. Build outputs, logs and result files were left out.
