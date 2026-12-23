//! What one call costs, counted instead of timed, and how that compares with
//! an earlier run.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The system's allocator, counting. Memory given back is not counted.
pub struct CountingAllocator;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);

fn count(bytes: usize) {
    ALLOCATIONS.fetch_add(1, Relaxed);
    ALLOCATED_BYTES.fetch_add(bytes as u64, Relaxed);
}

// SAFETY: every call goes to `System` unchanged.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
    }
}

/// What is counted. `None` where the system does not tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub instructions: Option<u64>,
    pub cycles: Option<u64>,
    pub allocations: Option<u64>,
    pub allocated_bytes: Option<u64>,
}

impl Counts {
    pub const NAMES: [&'static str; 4] = ["instructions", "cycles", "allocations", "bytes"];

    pub fn values(self) -> [Option<u64>; 4] {
        [
            self.instructions,
            self.cycles,
            self.allocations,
            self.allocated_bytes,
        ]
    }

    fn from_values([instructions, cycles, allocations, allocated_bytes]: [Option<u64>; 4]) -> Self {
        Self {
            instructions,
            cycles,
            allocations,
            allocated_bytes,
        }
    }

    fn zip(self, other: Self, f: impl Fn(u64, u64) -> u64) -> Self {
        let (a, b) = (self.values(), other.values());
        Self::from_values(std::array::from_fn(|i| Some(f(a[i]?, b[i]?))))
    }

    /// The smaller of each: other programs only ever add.
    pub fn least(self, other: Self) -> Self {
        self.zip(other, u64::min)
    }

    /// Everything so far.
    fn now() -> Self {
        let (instructions, cycles) = cpu();
        Self {
            instructions,
            cycles,
            allocations: Some(ALLOCATIONS.load(Relaxed)),
            allocated_bytes: Some(ALLOCATED_BYTES.load(Relaxed)),
        }
    }

    /// Count what `body` does on this thread.
    pub fn of(body: &mut dyn FnMut()) -> Self {
        let before = Self::now();
        body();
        Self::now().zip(before, |after, before| after - before)
    }
}

/// Instructions and cycles so far. Of this thread only on Windows, where the
/// count for the process lags behind; of the process on macOS.
#[cfg(windows)]
fn cpu() -> (Option<u64>, Option<u64>) {
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
    let mut cycles = 0;
    // SAFETY: the pointer is valid for the call.
    let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    (None, (ok != 0).then_some(cycles))
}

#[cfg(target_os = "macos")]
fn cpu() -> (Option<u64>, Option<u64>) {
    // SAFETY: the buffer has the type that RUSAGE_INFO_V4 stands for, and
    // zeros are valid for it.
    unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        let buffer = (&mut usage as *mut libc::rusage_info_v4).cast();
        let failed = libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, buffer) != 0;
        if failed || usage.ri_instructions == 0 {
            return (None, None);
        }
        (Some(usage.ri_instructions), Some(usage.ri_cycles))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn cpu() -> (Option<u64>, Option<u64>) {
    (None, None)
}

/// How far each count may grow, in percent, before it is a regression.
/// Cycles never are one: the same program differs by 20% and more from run to
/// run, with the caches and what else the machine does. Criterion judges time.
const LIMITS: [f64; 4] = [2.0, f64::INFINITY, 0.0, 1.0];

/// The change of each count from `old` to `new` in percent, and whether it is
/// a regression. `None` where one of the two is missing.
pub fn changes(old: Counts, new: Counts) -> [Option<(f64, bool)>; 4] {
    let (old, new) = (old.values(), new.values());
    std::array::from_fn(|i| {
        let (old, new) = (old[i]? as f64, new[i]? as f64);
        let percent = if old == new {
            0.0
        } else {
            100.0 * (new - old) / old
        };
        Some((percent, percent > LIMITS[i]))
    })
}

/// Counts by benchmark, as kept in a file.
pub type Results = BTreeMap<String, Counts>;

pub fn write(results: &Results) -> String {
    let mut text = format!("benchmark\t{}\n", Counts::NAMES.join("\t"));
    for (id, counts) in results {
        text += id;
        for value in counts.values() {
            text += "\t";
            text += &value.map_or("-".into(), |v| v.to_string());
        }
        text += "\n";
    }
    text
}

/// Reads what `write` wrote. `None` if it is something else.
pub fn read(text: &str) -> Option<Results> {
    let mut lines = text.lines();
    if lines.next()? != format!("benchmark\t{}", Counts::NAMES.join("\t")) {
        return None;
    }
    lines
        .map(|line| {
            let mut fields = line.split('\t');
            let id = fields.next()?.to_string();
            let mut values = [None; 4];
            for value in &mut values {
                *value = match fields.next()? {
                    "-" => None,
                    number => Some(number.parse().ok()?),
                };
            }
            Some((id, Counts::from_values(values)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(values: [u64; 4]) -> Counts {
        Counts::from_values(values.map(Some))
    }

    #[test]
    fn results_come_back_from_the_file_as_they_went_in() {
        let results = Results::from([
            ("ecs::spawn/100".to_string(), counts([1, 2, 3, 4])),
            (
                "plain".to_string(),
                Counts {
                    cycles: Some(7),
                    ..Counts::default()
                },
            ),
        ]);
        assert_eq!(read(&write(&results)), Some(results));
        assert_eq!(read("something else"), None);
        assert_eq!(read(""), None);
    }

    #[test]
    fn growth_beyond_the_limit_is_a_regression_and_shrinking_never_is() {
        let old = counts([1_000, 1_000, 10, 1_000]);
        let regressed = |new| changes(old, counts(new)).map(|c| c.unwrap().1);
        assert_eq!(regressed([1_010, 1_100, 10, 1_005]), [false; 4]);
        assert_eq!(
            regressed([1_030, 9_000, 11, 1_020]),
            [true, false, true, true]
        );
        assert_eq!(regressed([1, 1, 1, 1]), [false; 4]);
        assert!(
            changes(counts([0; 4]), counts([0, 0, 1, 1]))[2].unwrap().1,
            "from none to one"
        );
        assert_eq!(changes(Counts::default(), old), [None; 4]);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn more_work_takes_more_cycles() {
        let work = |rounds: u64| {
            let mut body = || {
                std::hint::black_box((0..rounds).fold(1u64, |a, b| std::hint::black_box(a ^ b)));
            };
            (0..5)
                .map(|_| Counts::of(&mut body))
                .reduce(Counts::least)
                .unwrap()
                .cycles
                .unwrap()
        };
        let (little, much) = (work(1_000_000), work(10_000_000));
        assert!(
            much > 4 * little,
            "{little} cycles, then {much} for ten times the work"
        );
    }
}
