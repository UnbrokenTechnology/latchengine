//! The two ways to spread cells over servers, and how each reacts to load.
//!
//! None of this is in the engine: it has the seam (`AuthorityMap`, one
//! function from cell to server) and nothing behind it. These are the
//! smallest models that follow the design docs. Whole numbers only, and
//! only what the servers knew after the tick before.

use crate::tiles::Tiles;
use latch_core::scheduler::TickInfo;
use latch_core::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// The hash ring of the networking doc: cells never move.
    Ring,
    /// The ring with bounded loads: a server above 125% of the mean passes
    /// cells on to the next one on the ring with room.
    RingShed,
    /// Ranges on the Hilbert curve; two neighbours compare their loads and
    /// the heavier sheds cells at their common end (Steven's description).
    RangeNeighbours,
    /// The same ranges and moves, but every border knows the load of the
    /// whole curve and heads for its even share.
    RangeTotals,
}

impl Rule {
    pub const ALL: [Self; 4] = [
        Self::Ring,
        Self::RingShed,
        Self::RangeNeighbours,
        Self::RangeTotals,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ring => "ring",
            Self::RingShed => "ring+shed",
            Self::RangeNeighbours => "hilbert neighbours",
            Self::RangeTotals => "hilbert totals",
        }
    }
}

/// Points per server on the ring.
const POINTS: u64 = 128;
/// Share of the mean load that may cross one border (or leave one server of
/// the ring) per tick, in percent. One cell may always go.
pub const BUDGET: u64 = 5;
/// Neighbours leave a difference below this share of the mean alone.
const EVEN: u64 = 2;

fn hash(value: u64, salt: u64) -> u64 {
    TickInfo { tick: 0, seed: 27 }.random(Key(value), salt)
}

/// Position on the curve of cell (x, z) in a square of `across` cells.
fn hilbert(across: i32, mut x: i32, mut z: i32) -> usize {
    let (mut place, mut half) = (0usize, across / 2);
    while half > 0 {
        let (right, up) = (i32::from(x & half > 0), i32::from(z & half > 0));
        place += (half as usize * half as usize) * ((3 * right) ^ up) as usize;
        if up == 0 {
            if right == 1 {
                x = across - 1 - x;
                z = across - 1 - z;
            }
            std::mem::swap(&mut x, &mut z);
        }
        half /= 2;
    }
    place
}

pub struct Owners {
    rule: Rule,
    servers: usize,
    budget: u64,
    /// Server of each cell.
    pub of: Vec<u16>,
    /// Ranges: the cells along the curve; server `i` has
    /// `curve[cuts[i]..cuts[i + 1]]`.
    curve: Vec<usize>,
    cuts: Vec<usize>,
    /// Ring: servers by point, the first point of each cell, and the cells
    /// in the order of their hashes.
    ring: Vec<u16>,
    first: Vec<usize>,
    order: Vec<usize>,
    /// Cells that changed server in the last [`balance`](Self::balance).
    pub moved: Vec<(usize, u16)>,
}

impl Owners {
    /// Ranges start even for the bodies in `load` (per cell).
    pub fn new(rule: Rule, tiles: &Tiles, servers: usize, load: &[u32], budget: u64) -> Self {
        let cells = tiles.count();
        let mut points: Vec<(u64, u16)> = (0..servers as u64 * POINTS)
            .map(|i| (hash(i, 1), (i / POINTS) as u16))
            .collect();
        points.sort_unstable();
        let place = |c: usize| hash(tiles.id(c).0, 2);
        let first = (0..cells)
            .map(|c| points.partition_point(|p| p.0 < place(c)) % points.len())
            .collect::<Vec<_>>();
        let mut order: Vec<usize> = (0..cells).collect();
        order.sort_by_key(|&c| (place(c), c));
        let mut curve: Vec<usize> = (0..cells).collect();
        curve.sort_by_key(|&c| hilbert(tiles.across, tiles.id(c).x(), tiles.id(c).z()));
        let ring: Vec<u16> = points.into_iter().map(|p| p.1).collect();

        let mut of: Vec<u16> = first.iter().map(|&p| ring[p]).collect();
        let mut cuts = vec![0; servers + 1];
        if matches!(rule, Rule::RangeNeighbours | Rule::RangeTotals) {
            let total: u64 = load.iter().map(|&n| u64::from(n)).sum();
            let (mut server, mut before) = (0, 0u64);
            for (at, &c) in curve.iter().enumerate() {
                // To the server whose share the middle of the cell falls in.
                let middle = 2 * before + u64::from(load[c]);
                while server + 1 < servers
                    && middle * servers as u64 >= 2 * total * (server as u64 + 1)
                {
                    server += 1;
                    cuts[server] = at;
                }
                of[c] = server as u16;
                before += u64::from(load[c]);
            }
            for cut in &mut cuts[server + 1..] {
                *cut = cells;
            }
        }
        Self {
            rule,
            servers,
            budget,
            of,
            curve,
            cuts,
            ring,
            first,
            order,
            moved: Vec::new(),
        }
    }

    /// Before tick `tick`: `cells` and `loads` are the bodies per cell and
    /// per server after the tick before.
    pub fn balance(&mut self, tick: u64, cells: &[u32], loads: &[u64]) {
        self.moved.clear();
        let total: u64 = loads.iter().sum();
        let mean = (total / self.servers as u64).max(1);
        let budget = (mean * self.budget / 100).max(1);
        match self.rule {
            Rule::Ring => {}
            Rule::RingShed => self.pass_on(cells, loads.to_vec(), mean, budget),
            Rule::RangeNeighbours => {
                // Every server talks to one neighbour per tick, in turns.
                for border in (1..self.servers).filter(|b| (*b as u64 + tick).is_multiple_of(2)) {
                    let (left, right) = (loads[border - 1], loads[border]);
                    let gap = left.abs_diff(right);
                    if gap * 100 > mean * EVEN {
                        let ends = (self.cuts[border - 1], self.cuts[border + 1]);
                        self.shift(border, left < right, gap, budget, ends, cells);
                    }
                }
            }
            Rule::RangeTotals => {
                let old = self.cuts.clone();
                let mut before = 0;
                for border in 1..self.servers {
                    before += loads[border - 1];
                    let share = total * border as u64 / self.servers as u64;
                    let off = before.abs_diff(share);
                    if off * 100 > mean * EVEN {
                        // Only what the two neighbours held before this tick.
                        let ends = (old[border - 1].max(self.cuts[border - 1]), old[border + 1]);
                        self.shift(border, before < share, 2 * off, budget, ends, cells);
                    }
                }
            }
        }
    }

    /// Move the border between servers `border - 1` and `border` cell by
    /// cell, as long as each cell makes `gap` smaller: moving `n` bodies
    /// takes 2n off it.
    fn shift(
        &mut self,
        border: usize,
        up: bool,
        mut gap: u64,
        budget: u64,
        ends: (usize, usize),
        cells: &[u32],
    ) {
        let mut sent = 0;
        loop {
            let cut = self.cuts[border];
            let at = match up {
                true if cut < ends.1 => cut,
                false if cut > ends.0 => cut - 1,
                _ => break,
            };
            let cell = self.curve[at];
            let bodies = u64::from(cells[cell]);
            if bodies >= gap || (sent > 0 && sent + bodies > budget) {
                break;
            }
            let after = gap.abs_diff(2 * bodies);
            let done = 2 * bodies >= gap;
            self.cuts[border] = if up { cut + 1 } else { cut - 1 };
            let to = if up { border - 1 } else { border };
            self.give(cell, to as u16);
            sent += bodies;
            gap = after;
            if done {
                break;
            }
        }
    }

    fn give(&mut self, cell: usize, to: u16) {
        self.moved.push((cell, self.of[cell]));
        self.of[cell] = to;
    }

    /// The ring with bounded loads.
    fn pass_on(&mut self, cells: &[u32], mut loads: Vec<u64>, mean: u64, budget: u64) {
        let (cap, room) = (mean * 125 / 100, mean * 110 / 100);
        let mut sent = vec![0u64; self.servers];
        let fits = |sent: u64, bodies: u64| sent == 0 || sent + bodies <= budget;
        // Guests go first, then a server's own cells.
        for own in [false, true] {
            if loads.iter().all(|&l| l <= cap) {
                break;
            }
            for i in 0..self.order.len() {
                let cell = self.order[i];
                let (from, bodies) = (self.of[cell] as usize, u64::from(cells[cell]));
                let home = self.ring[self.first[cell]] as usize == from;
                if bodies == 0 || home != own || loads[from] <= cap || !fits(sent[from], bodies) {
                    continue;
                }
                let walk = (0..self.ring.len())
                    .map(|n| self.ring[(self.first[cell] + n) % self.ring.len()] as usize);
                let next = walk
                    .into_iter()
                    .find(|&s| s != from && loads[s] + bodies <= cap);
                // A cell too big for everybody still goes where it hurts less.
                let lightest = (0..self.servers)
                    .min_by_key(|&s| (loads[s], s))
                    .expect("servers");
                let to = next.unwrap_or(lightest);
                if loads[to] + bodies < loads[from] {
                    loads[from] -= bodies;
                    loads[to] += bodies;
                    sent[from] += bodies;
                    self.give(cell, to as u16);
                }
            }
        }
        // Guests go home once there is clearly room again.
        for i in 0..self.order.len() {
            let cell = self.order[i];
            let (from, home) = (self.of[cell] as usize, self.ring[self.first[cell]] as usize);
            let bodies = u64::from(cells[cell]);
            let left_now = self.moved.iter().any(|m| m.0 == cell);
            if from != home && !left_now && loads[home] + bodies <= room && fits(sent[from], bodies)
            {
                loads[from] -= bodies;
                loads[home] += bodies;
                sent[from] += bodies;
                self.give(cell, home as u16);
            }
        }
    }
}
