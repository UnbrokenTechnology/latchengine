//! Counts, per tick, what one rule costs: loads, hand-overs, copies.

use crate::owners::{Owners, Rule, BUDGET};
use crate::tiles::{cell, Bin, Tiles, SPOTS};

/// A cell that goes back to the server it left at most a second ago flaps.
const FLAP: u64 = 62;

/// One cell size: where the bodies are.
pub struct Field {
    pub tiles: Tiles,
    pub bins: Vec<u32>,
    pub cells: Vec<u32>,
}

impl Field {
    pub fn new(tiles: Tiles, at: impl Iterator<Item = Bin>) -> Self {
        let mut bins = vec![0; tiles.count() * SPOTS];
        let mut cells = vec![0; tiles.count()];
        for bin in at {
            bins[bin as usize] += 1;
            cells[cell(bin)] += 1;
        }
        Self { tiles, bins, cells }
    }

    pub fn apply(&mut self, moves: &[(Bin, Bin)]) {
        for &(from, to) in moves {
            self.bins[from as usize] -= 1;
            self.bins[to as usize] += 1;
            self.cells[cell(from)] -= 1;
            self.cells[cell(to)] += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub rule: Rule,
    pub servers: usize,
    /// Which cell size, by its place in the list of fields.
    pub field: usize,
    /// Moves nothing while the crowd gathers or leaves, and then has to
    /// catch up at once.
    pub late: bool,
}

/// One tick of one setup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub heaviest: u64,
    pub lightest: u64,
    /// Bodies that changed server, and those of them whose cell did.
    pub handed: u64,
    pub reassigned: u64,
    /// Cells with bodies in them that changed server.
    pub cells_moved: u64,
    pub flaps: u64,
}

/// Copies held for one tick, by all servers and with the bodies of the one
/// that has the most to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Copies {
    pub held: u64,
    pub busiest: u64,
}

pub struct Tally {
    pub setup: Setup,
    pub owners: Owners,
    /// Owners before the last tick's moves.
    before: Vec<u16>,
    pub loads: Vec<u64>,
    /// Per cell: the server it left last, and when.
    left: Vec<(u16, u64)>,
}

impl Tally {
    pub fn new(setup: Setup, field: &Field, budget: u64) -> Self {
        let owners = Owners::new(
            setup.rule,
            &field.tiles,
            setup.servers,
            &field.cells,
            budget,
        );
        let before = owners.of.clone();
        let left = vec![(u16::MAX, 0); before.len()];
        let mut tally = Self {
            setup,
            owners,
            before,
            loads: Vec::new(),
            left,
        };
        tally.weigh(field);
        tally
    }

    fn weigh(&mut self, field: &Field) {
        self.loads.clear();
        self.loads.resize(self.setup.servers, 0);
        for (&owner, &bodies) in self.owners.of.iter().zip(&field.cells) {
            self.loads[owner as usize] += u64::from(bodies);
        }
    }

    /// Move cells for the coming tick, knowing only the last one. `field`
    /// still has the bodies of the last tick.
    pub fn balance(&mut self, tick: u64, field: &Field, paused: bool) -> Tick {
        for &(cell, _) in &self.owners.moved {
            self.before[cell] = self.owners.of[cell];
        }
        self.owners.moved.clear();
        if !(paused && self.setup.late) {
            self.owners.balance(tick, &field.cells, &self.loads);
        }
        let mut count = Tick::default();
        for &(cell, from) in &self.owners.moved {
            let bodies = u64::from(field.cells[cell]);
            count.reassigned += bodies;
            count.cells_moved += u64::from(bodies > 0);
            let (last, when) = self.left[cell];
            if bodies > 0 && last == self.owners.of[cell] && tick - when <= FLAP {
                count.flaps += 1;
            }
            self.left[cell] = (from, tick);
        }
        count
    }

    /// `field` now has the bodies of this tick, which moved by `moves`.
    pub fn count(&mut self, field: &Field, moves: &[(Bin, Bin)], mut count: Tick) -> Tick {
        // Bodies that stayed in a cell that moved, then those that walked.
        count.handed = count.reassigned;
        for &(from, to) in moves {
            let (from, to) = (cell(from), cell(to));
            if from != to {
                let (old, new) = (self.before[from], self.owners.of[from]);
                count.handed -= u64::from(old != new);
                count.handed += u64::from(old != self.owners.of[to]);
            }
        }
        self.weigh(field);
        count.heaviest = self.loads.iter().copied().max().unwrap_or(0);
        count.lightest = self.loads.iter().copied().min().unwrap_or(0);
        count
    }

    pub fn copies(&self, field: &Field) -> Copies {
        let mut work = self.loads.clone();
        let mut held = 0;
        field
            .tiles
            .copies(&field.bins, &self.owners.of, |server, copies| {
                held += copies;
                work[server] += copies;
            });
        Copies {
            held,
            busiest: work.into_iter().max().unwrap_or(0),
        }
    }
}

/// Every setup for these server counts and `fields` cell sizes.
pub fn setups(servers: &[usize], fields: usize) -> Vec<Setup> {
    let mut all = Vec::new();
    for field in 0..fields {
        for &servers in servers {
            for rule in Rule::ALL {
                all.push(Setup {
                    rule,
                    servers,
                    field,
                    late: false,
                });
                if rule != Rule::Ring {
                    all.push(Setup {
                        rule,
                        servers,
                        field,
                        late: true,
                    });
                }
            }
        }
    }
    all
}

pub const DEFAULT_BUDGET: u64 = BUDGET;
