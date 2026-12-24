//! Marks functions as benchmarks and collects them for a harness to run.
//!
//! ```
//! use benchmark::benchmark;
//!
//! #[benchmark]
//! fn sum() -> u64 {
//!     (0..1_000u64).map(std::hint::black_box).sum()
//! }
//!
//! // `setup` is not measured. `args` gives one case per value. `fresh`, because
//! // sorting numbers that are sorted already is another benchmark.
//! #[benchmark(setup = numbers, args = [100, 10_000], fresh)]
//! fn sort(numbers: &mut Vec<u32>) {
//!     numbers.sort_unstable();
//! }
//!
//! fn numbers(count: u32) -> Vec<u32> {
//!     (0..count).rev().collect()
//! }
//! # fn main() {}
//! ```
//!
//! The state from `setup` is kept from one call to the next, which suits a
//! world that is ticked over and over. With `fresh`, for a call that uses its
//! state up, every call gets a new one.
//!
//! The return value goes through `black_box`, so return the result of a
//! calculation to keep the compiler from removing it.
//!
//! A crate's benchmarks are found when the harness links that crate; see
//! `docs/benchmarks.md`.

pub use benchmark_macros::benchmark;
#[doc(hidden)]
pub use inventory;

/// Runs the cases of the benchmarks, one way or another.
pub trait Runner {
    /// Measure one case. `prepare` does the setup and returns the code to
    /// measure; it is not called for a case that is skipped. With `fresh`,
    /// each returned closure may be called only once.
    fn case(&mut self, id: &str, fresh: bool, prepare: &mut dyn FnMut() -> Box<dyn FnMut()>);
}

type Run = fn(&str, &mut dyn Runner);

/// A function marked `#[benchmark]`.
pub struct Benchmark {
    path: &'static str,
    run: Run,
}

inventory::collect!(Benchmark);

impl Benchmark {
    #[doc(hidden)]
    pub const fn new(path: &'static str, run: Run) -> Self {
        Self { path, run }
    }

    /// Module path and name of the function.
    pub fn path(&self) -> &'static str {
        self.path
    }

    /// Run every case, called `name` or `name/arg`.
    pub fn run(&self, name: &str, runner: &mut dyn Runner) {
        (self.run)(name, runner);
    }
}

/// Every benchmark linked into this program, by path.
pub fn all() -> Vec<&'static Benchmark> {
    let mut all: Vec<_> = inventory::iter::<Benchmark>.into_iter().collect();
    all.sort_by_key(|b| b.path);
    all
}
