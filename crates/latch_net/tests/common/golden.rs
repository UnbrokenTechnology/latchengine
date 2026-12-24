//! Recordings in `tests/golden`: the seed and inputs of a game and the state
//! hash after each of its ticks.
//!
//! One line each: `seed <n>`, `input <tick> <key> <a> <b> <c> <d> <ticks
//! late> <server>`, `hash <16 hex digits>` in tick order.

use super::{Case, Given, Ran, SEED};
use latch_core::ecs::Component;
use latch_core::Key;
use std::fmt::Write;
use std::path::PathBuf;

/// An input that a recording can hold.
pub trait Recorded: Component + Copy + Send + Sync {
    fn to_numbers(self) -> [i32; 4];
    fn from_numbers(numbers: [i32; 4]) -> Self;
}

pub struct Golden {
    name: &'static str,
    hashes: Vec<u64>,
}

fn path(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    dir.join(format!("{name}.txt"))
}

/// Replace the inputs of `case` by the recorded ones and return the hashes.
/// With `LATCH_RECORD_GOLDEN` set, record the case as it is instead.
pub fn load<T: Recorded>(name: &'static str, case: &mut Case<T>) -> Golden {
    if std::env::var_os("LATCH_RECORD_GOLDEN").is_some() {
        record(name, case);
    }
    recorded(name, case)
}

/// As `load`, and never records.
pub fn recorded<T: Recorded>(name: &'static str, case: &mut Case<T>) -> Golden {
    let text = std::fs::read_to_string(path(name)).expect("a recording");
    let (mut inputs, mut hashes) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["seed", seed] => assert_eq!(seed.parse(), Ok(SEED)),
            ["hash", hash] => hashes.push(u64::from_str_radix(hash, 16).unwrap()),
            ["input", tick, key, a, b, c, d, late, to] => inputs.push(Given {
                tick: tick.parse().unwrap(),
                key: Key(key.parse().unwrap()),
                value: T::from_numbers([a, b, c, d].map(|n| n.parse().unwrap())),
                late: late.parse().unwrap(),
                to: to.parse().unwrap(),
            }),
            _ => panic!("{name}: cannot read {line:?}"),
        }
    }
    assert!(hashes.len() >= 1_000, "{name}: only {} ticks", hashes.len());
    case.inputs = inputs;
    Golden { name, hashes }
}

fn record<T: Recorded>(name: &str, case: &Case<T>) {
    let mut out = format!("seed {SEED}\n");
    for i in &case.inputs {
        let [a, b, c, d] = i.value.to_numbers();
        let (tick, key, late, to) = (i.tick, i.key.0, i.late, i.to);
        writeln!(out, "input {tick} {key} {a} {b} {c} {d} {late} {to}").unwrap();
    }
    for seen in case.alone().log.settled.values() {
        writeln!(out, "hash {:016x}", seen.hash).unwrap();
    }
    std::fs::write(path(name), out).unwrap();
}

impl Golden {
    /// The first tick after which the servers together did not have the
    /// recorded state.
    pub fn first_difference(&self, servers: &[Ran]) -> Option<u64> {
        let same = |tick: u64, expected: u64| {
            let parts = servers.iter().map(|s| s.log.settled[&tick].hash);
            parts.fold(0u64, u64::wrapping_add) == expected
        };
        let mut ticks = (0..).zip(&self.hashes);
        ticks.find(|(tick, &hash)| !same(*tick, hash)).map(|t| t.0)
    }

    /// Panics unless the servers together had the recorded states.
    pub fn check(&self, how: &str, servers: &[Ran]) {
        let differs = self.first_difference(servers);
        assert_eq!(differs, None, "{}, {how}: first other tick", self.name);
        for server in servers {
            assert_eq!(server.log.settled.len(), self.hashes.len());
        }
        println!(
            "{} {}, {}: {how}: {} ticks as recorded, last {:016x}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.name,
            self.hashes.len(),
            self.hashes[self.hashes.len() - 1]
        );
    }
}
