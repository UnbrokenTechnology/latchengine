//! From ticks to one row per run, and from the rows of several seeds to
//! medians. Reports only: nothing here is read by a step, so floats are fine.

use crate::check::BYTES;
use crate::scenario::{Phase, Times};
use crate::tally::{Copies, Setup, Tick};

/// Caught up: the heaviest server at most this percentage of the mean...
const CAUGHT_UP: u64 = 125;
/// ...for a second.
const STEADY: u64 = 62;
/// More than this percentage of the mean is over a server's limit: servers
/// with half as much again as they need on average.
const LIMIT: u64 = 150;

#[derive(Default)]
struct Mean {
    sum: u64,
    count: u64,
    most: u64,
}
impl Mean {
    fn add(&mut self, value: u64) {
        self.sum += value;
        self.count += 1;
        self.most = self.most.max(value);
    }
    fn get(&self) -> f64 {
        self.sum as f64 / self.count.max(1) as f64
    }
}

/// The run of one setup so far.
#[derive(Default)]
pub struct Watch {
    copies: Mean,
    handed: Mean,
    reassigned: Mean,
    stay_copies: Mean,
    stay_handed: Mean,
    stay_heaviest: Mean,
    stay_lightest: Mean,
    stay_busiest: Mean,
    spread_heaviest: Mean,
    heaviest: Mean,
    over: u64,
    even_since: Option<u64>,
    caught: [Option<u64>; 2],
    moved: u64,
    flaps: u64,
}

impl Watch {
    pub fn add(
        &mut self,
        tick: u64,
        phase: Phase,
        times: Times,
        bodies: u64,
        servers: u64,
        seen: (Tick, Option<Copies>),
    ) {
        let (count, copies) = seen;
        self.handed.add(count.handed);
        self.reassigned.add(count.reassigned);
        self.heaviest.add(count.heaviest);
        self.moved += count.cells_moved;
        self.flaps += count.flaps;
        self.over += u64::from(count.heaviest * servers * 100 > bodies * LIMIT);
        if let Some(copies) = copies {
            self.copies.add(copies.held);
        }
        match phase {
            Phase::Spread => self.spread_heaviest.add(count.heaviest),
            Phase::Stay => {
                self.stay_handed.add(count.handed);
                self.stay_heaviest.add(count.heaviest);
                self.stay_lightest.add(count.lightest);
                if let Some(copies) = copies {
                    self.stay_copies.add(copies.held);
                    self.stay_busiest.add(copies.busiest);
                }
            }
            _ => {}
        }
        if count.heaviest * servers * 100 > bodies * CAUGHT_UP {
            self.even_since = None;
            return;
        }
        let since = *self.even_since.get_or_insert(tick);
        let (event, slot) = match phase {
            Phase::Stay => (times.formed, 0),
            Phase::After => (times.gone, 1),
            _ => return,
        };
        let since = since.max(event);
        if self.caught[slot].is_none() && tick - since >= STEADY {
            self.caught[slot] = Some(since - event);
        }
    }

    /// The numbers of a run, in the order of [`COLUMNS`].
    pub fn row(&self, bodies: u64, servers: u64) -> Vec<f64> {
        let mean = bodies as f64 / servers as f64;
        let kilobytes = |bodies: f64| bodies * BYTES as f64 / 1000.0;
        let ticks = |caught: Option<u64>| caught.map_or(f64::INFINITY, |t| t as f64);
        vec![
            self.copies.get(),
            self.stay_copies.get(),
            self.copies.most as f64,
            self.handed.get(),
            self.stay_handed.get(),
            self.handed.most as f64,
            self.reassigned.get(),
            kilobytes(self.copies.get() + self.handed.get()),
            kilobytes(self.stay_copies.get() + self.stay_handed.get()),
            self.spread_heaviest.get() / mean,
            self.stay_heaviest.get() / mean,
            self.stay_lightest.get() / mean,
            self.heaviest.most as f64 / mean,
            self.stay_busiest.get() / mean,
            ticks(self.caught[0]),
            ticks(self.caught[1]),
            100.0 * self.over as f64 / self.heaviest.count.max(1) as f64,
            self.moved as f64,
            self.flaps as f64,
        ]
    }
}

/// Copies and hand-overs per tick over all servers; loads as multiples of
/// the mean; catching up in ticks (`inf`: not within 3,000).
pub const COLUMNS: [&str; 19] = [
    "copies",
    "copies_stay",
    "copies_max",
    "handed",
    "handed_stay",
    "handed_max",
    "reassigned",
    "kb",
    "kb_stay",
    "heaviest_spread",
    "heaviest_stay",
    "lightest_stay",
    "heaviest_max",
    "work_stay",
    "catch_formed",
    "catch_gone",
    "over_limit_percent",
    "cells_moved",
    "flaps",
];

pub fn label(setup: &Setup) -> String {
    format!(
        "{}{}",
        setup.rule.name(),
        if setup.late { ", late" } else { "" }
    )
}

/// Median, and lowest to highest, of one column over the seeds.
fn cell(rows: &[Vec<f64>], column: &str) -> String {
    let at = COLUMNS.iter().position(|c| *c == column).expect("a column");
    let mut values: Vec<f64> = rows.iter().map(|r| r[at]).collect();
    values.sort_by(f64::total_cmp);
    let show = |v: f64| match v {
        v if v.is_infinite() => "never".into(),
        v if column.contains("st_") => format!("{v:.2}"),
        v if column == "work_stay" => format!("{v:.2}"),
        v => format!("{v:.0}"),
    };
    let (low, middle, high) = (
        values[0],
        values[values.len() / 2],
        values[values.len() - 1],
    );
    if show(low) == show(high) {
        return show(middle);
    }
    format!("{} ({}-{})", show(middle), show(low), show(high))
}

/// `rows[setup][seed]`.
pub fn table(setups: &[Setup], metres: &[i32], rows: &[Vec<Vec<f64>>]) {
    println!("| Cells | Servers | Rule | Copies/tick, whole | stay | Handed/tick, whole | stay | kB/tick, stay | Heaviest/mean, stay | lightest | worst | with copies | Ticks to catch up: formed | gone | Over limit, % of ticks | Cells moved | Flaps |");
    println!("|{}", "---|".repeat(17));
    for (setup, rows) in setups.iter().zip(rows) {
        let columns = [
            "copies",
            "copies_stay",
            "handed",
            "handed_stay",
            "kb_stay",
            "heaviest_stay",
            "lightest_stay",
            "heaviest_max",
            "work_stay",
            "catch_formed",
            "catch_gone",
            "over_limit_percent",
            "cells_moved",
            "flaps",
        ];
        let cells: Vec<String> = columns.iter().map(|c| cell(rows, c)).collect();
        println!(
            "| {} m | {} | {} | {} |",
            metres[setup.field],
            setup.servers,
            label(setup),
            cells.join(" | ")
        );
    }
}
