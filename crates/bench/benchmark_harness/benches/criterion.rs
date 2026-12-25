//! Time per call, with Criterion's statistics. See `docs/benchmarks.md`.

use benchmark::Runner;
use criterion::{BatchSize, Criterion};
use std::time::Duration;

struct Timed(Criterion);

impl Runner for Timed {
    fn case(&mut self, id: &str, fresh: bool, prepare: &mut dyn FnMut() -> Box<dyn FnMut()>) {
        let mut body = None;
        self.0.bench_function(id, |bencher| {
            if fresh {
                bencher.iter_batched(
                    &mut *prepare,
                    |mut body| {
                        body();
                        body
                    },
                    BatchSize::PerIteration,
                );
            } else {
                bencher.iter(body.get_or_insert_with(&mut *prepare));
            }
        });
    }
}

fn main() {
    benchmark_harness::steady();
    let criterion = Criterion::default()
        .sample_size(20)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3))
        // Unchanged code differs by up to this much between runs on a laptop.
        .noise_threshold(0.15)
        .configure_from_args();
    let mut timed = Timed(criterion);
    benchmark_harness::run_all(&mut timed);
    timed.0.final_summary();
}
