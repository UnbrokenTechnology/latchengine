//! The engine's benchmarks, and what its two programs share.
//!
//! `cargo bench -p benchmark_harness --bench criterion` measures time,
//! `--bench counters` counts what one call does. See `docs/benchmarks.md`.

mod collision;
mod ecs;
mod scheduler;
mod steady;

/// The scenes of latch_core's own tests.
#[path = "../../../latch_core/tests/common/mod.rs"]
mod common;

pub mod counters;

use benchmark::Runner;
pub use steady::steady;

// A crate that marks functions of its own has to be linked to be seen here:
// use latch_example as _;

/// Give every benchmark to `runner`.
pub fn run_all(runner: &mut dyn Runner) {
    let all = benchmark::all();
    assert!(!all.is_empty(), "no benchmarks were linked in");
    for benchmark in all {
        let path = benchmark.path();
        benchmark.run(path.strip_prefix("benchmark_harness::").unwrap_or(path), runner);
    }
}
