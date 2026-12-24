# Benchmarks

Mark a function with `#[benchmark]` and the harness runs it in two ways:

```sh
cargo bench -p benchmark_harness --bench criterion   # time per call
cargo bench -p benchmark_harness --bench counters    # what one call does
```

Add `-- collision` to run only the benchmarks with that text in their name.

## Check a change for regressions

Results are kept per machine, in the target directory. Save a baseline before the change and compare after it:

```sh
cargo bench -p benchmark_harness --bench criterion -- --save-baseline main
cargo bench -p benchmark_harness --bench counters -- --save-baseline main
# change the code
cargo bench -p benchmark_harness --bench criterion -- --baseline main
cargo bench -p benchmark_harness --bench counters -- --baseline main
```

- **criterion** prints "Performance has regressed" for a case that got slower. It warns only: the exit code stays 0.
- **counters** marks what got worse with `!` and exits with 1.

Without these options both compare with the last run.

## Write a benchmark

```rust
use benchmark::benchmark;

#[benchmark]
fn sum() -> u64 {
    (0..1_000u64).map(std::hint::black_box).sum()
}

// `setup` is not measured. `args` gives one case per value.
#[benchmark(setup = pile, args = [10_000, 100_000])]
fn tick(world: &mut World) {
    // ...
}
```

- The state from `setup` is kept from call to call. Add `fresh` if a call uses it up, or if the scene changes as it runs: every call then gets a new state.
- Return the result of a calculation. The harness hides it from the compiler, which could otherwise remove the work.
- The engine's benchmarks are in `crates/bench/benchmark_harness/src/`. Another crate can mark its own functions: give it the `benchmark` dependency, and add the crate to the harness's dependencies with a `use the_crate as _;` in its `lib.rs`.

## What is counted

| Count | Windows | macOS | A regression when it grows by |
|---|---|---|---|
| Instructions | – | yes | more than 2% |
| Cycles | yes | yes | never: shown for information |
| Allocations | yes | yes | any |
| Bytes allocated | yes | yes | more than 1% |

Each is the least of several calls. Memory given back is not counted. Cache misses are not counted: Windows gives them only to administrators, and macOS only through Instruments (`xctrace`). See [#17](https://github.com/UnbrokenTechnology/latchengine/issues/17).

## Noise

- Both programs use one thread, because sharing work between fast and slow cores makes times differ from run to run. To measure with more, set `RAYON_NUM_THREADS`, and compare only with a baseline made the same way.
- Times are only comparable on a machine that does nothing else. Criterion reports a change only when it is clearly beyond 15%; on a quiet machine try `-- --noise-threshold 0.05`.
- Allocations are the same in every run, whatever else the machine does.

## Other measurements

The programs in `crates/latch_core/examples/` whose names end in `_bench` print tables for one question each, such as the scheduler against the same loops written by hand. They do not compare with earlier runs.
