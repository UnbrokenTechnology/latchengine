//! What `#[benchmark]` registers and how often it does the setup.

use benchmark::{benchmark, Runner};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static PLAIN_CALLS: AtomicUsize = AtomicUsize::new(0);
static SETUPS: AtomicUsize = AtomicUsize::new(0);

#[benchmark]
fn plain() {
    PLAIN_CALLS.fetch_add(1, Relaxed);
}

#[benchmark(setup = counter, args = [10, 20])]
fn kept(count: &mut usize) -> usize {
    *count += 1;
    *count
}

#[benchmark(setup = Vec::<u8>::new, fresh)]
fn used_up(bytes: &mut Vec<u8>) {
    assert!(bytes.is_empty(), "a fresh case got used state");
    bytes.push(1);
}

fn counter(start: usize) -> usize {
    SETUPS.fetch_add(1, Relaxed);
    start
}

/// Runs each case twice, except those whose id contains `skip`.
struct Twice {
    skip: &'static str,
    ids: Vec<(String, bool)>,
}

impl Runner for Twice {
    fn case(&mut self, id: &str, fresh: bool, prepare: &mut dyn FnMut() -> Box<dyn FnMut()>) {
        self.ids.push((id.into(), fresh));
        if id.contains(self.skip) {
            return;
        }
        let mut body = prepare();
        body();
        if fresh {
            body = prepare();
        }
        body();
    }
}

#[test]
fn every_marked_function_is_found_with_its_cases() {
    let mut runner = Twice {
        skip: "/20",
        ids: Vec::new(),
    };
    for benchmark in benchmark::all() {
        benchmark.run(benchmark.path(), &mut runner);
    }
    let expected = [
        ("attribute::kept/10", false),
        ("attribute::kept/20", false),
        ("attribute::plain", false),
        ("attribute::used_up", true),
    ];
    assert_eq!(
        runner.ids,
        expected.map(|(id, fresh)| (id.to_string(), fresh))
    );
    assert_eq!(PLAIN_CALLS.load(Relaxed), 2);
    assert_eq!(
        SETUPS.load(Relaxed),
        1,
        "state is kept between calls, and a skipped case is not set up"
    );
}
