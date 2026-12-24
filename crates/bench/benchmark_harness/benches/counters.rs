//! What one call does: instructions, cycles and allocations, on one thread.
//! See `docs/benchmarks.md`.

use benchmark::Runner;
use benchmark_harness::counters::{changes, read, write, CountingAllocator, Counts, Results};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Calls counted per case; the least of each count is reported. Stops at
/// `MAX_CALLS`, or after `MIN_CALLS` once `ENOUGH` time has passed.
const MIN_CALLS: usize = 5;
const MAX_CALLS: usize = 200;
const ENOUGH: Duration = Duration::from_millis(500);

const USAGE: &str = "usage: cargo bench -p benchmark_harness --bench counters -- [FILTER]
  --save-baseline NAME  keep the results under NAME
  --baseline NAME       compare with NAME; exit with 1 if anything got worse
Without either, compares with the last run and replaces it.";

struct Counted {
    filter: String,
    old: Results,
    new: Results,
    regressions: usize,
}

impl Runner for Counted {
    fn case(&mut self, id: &str, fresh: bool, prepare: &mut dyn FnMut() -> Box<dyn FnMut()>) {
        if !id.contains(&self.filter) {
            return;
        }
        let mut body = prepare();
        if !fresh {
            body(); // The first call may grow buffers that later calls reuse.
        }
        let mut least = Counts::of(&mut body);
        let started = Instant::now();
        for call in 1..MAX_CALLS {
            if call >= MIN_CALLS && started.elapsed() > ENOUGH {
                break;
            }
            if fresh {
                body = prepare();
            }
            least = least.least(Counts::of(&mut body));
        }

        let compared = self.old.get(id).map(|&old| changes(old, least));
        let mut line = format!("{id:<42}");
        for (i, value) in least.values().into_iter().enumerate() {
            let value = value.map_or("-".into(), grouped);
            let change = match compared.and_then(|c| c[i]) {
                Some((percent, worse)) => {
                    self.regressions += usize::from(worse);
                    format!("{percent:+.1}%{}", if worse { "!" } else { " " })
                }
                None => String::new(),
            };
            line += &format!("{value:>16} {change:>9}");
        }
        println!("{}", line.trim_end());
        self.new.insert(id.into(), least);
    }
}

/// 1234567 as 1,234,567.
fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Baselines live next to Criterion's, in the target directory.
fn file(name: &str) -> PathBuf {
    let program = std::env::current_exe().expect("path of this program");
    let target = program
        .ancestors()
        .nth(3)
        .expect("target/release/deps/program");
    target.join("counters").join(format!("{name}.tsv"))
}

fn main() -> ExitCode {
    let (mut filter, mut save, mut baseline) = (String::new(), None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => {} // Cargo adds it.
            "--save-baseline" => save = args.next(),
            "--baseline" => baseline = args.next(),
            _ if arg.starts_with('-') || !filter.is_empty() => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            _ => filter = arg,
        }
    }
    let compare_with = baseline.as_deref().or(save.as_deref()).unwrap_or("last");
    let old = std::fs::read_to_string(file(compare_with))
        .ok()
        .and_then(|text| read(&text));
    if baseline.is_some() && old.is_none() {
        eprintln!("no baseline at {}", file(compare_with).display());
        return ExitCode::from(2);
    }

    benchmark_harness::steady();
    print!("{:<42}", "one call, one thread");
    println!(
        "{}",
        Counts::NAMES
            .map(|name| format!("{name:>16} {:>9}", ""))
            .concat()
            .trim_end()
    );
    let mut counted = Counted {
        filter,
        old: old.unwrap_or_default(),
        new: Results::new(),
        regressions: 0,
    };
    benchmark_harness::run_all(&mut counted);

    let Counted {
        old,
        new,
        regressions,
        ..
    } = counted;
    if new.is_empty() {
        eprintln!("no benchmark matches");
        return ExitCode::from(2);
    }
    if regressions > 0 {
        println!("\n{regressions} counts got worse (marked !) compared with \"{compare_with}\"");
    }
    if baseline.is_none() {
        // Keep the entries of benchmarks that the filter left out.
        let mut all = old;
        all.extend(new);
        let path = file(save.as_deref().unwrap_or("last"));
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("create the directory");
        std::fs::write(&path, write(&all)).expect("write the results");
    }
    if baseline.is_some() && regressions > 0 {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
