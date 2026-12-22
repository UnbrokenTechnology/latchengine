//! The cells of the world and how many bodies are where in them: enough to
//! count, for any owners, exactly what the engine would hand over and copy.

use crate::crowd::{METRE, WORLD};
use latch_net::cell::CellGrid;
use latch_net::CellId;

/// The cells inside the world, numbered row by row, for one cell size and
/// one margin.
#[derive(Clone, Copy)]
pub struct Tiles {
    pub metres: i32,
    pub grid: CellGrid,
    /// Cells along one side of the world, a power of two.
    pub across: i32,
    margin: i32,
}

/// Where a body is, as far as owners matter: its cell, and for each of the
/// four sides whether the margin reaches one cell farther there.
pub type Bin = u32;
pub const SPOTS: usize = 16;

pub fn cell(bin: Bin) -> usize {
    bin as usize / SPOTS
}

impl Tiles {
    pub fn new(metres: i32, margin: i32) -> Self {
        let grid = CellGrid::units(metres * METRE);
        let across = WORLD / grid.side();
        assert!(across.count_ones() == 1 && across * grid.side() == WORLD);
        Self {
            metres,
            grid,
            across,
            margin,
        }
    }

    pub fn count(&self) -> usize {
        (self.across * self.across) as usize
    }

    /// Cells outside the world belong to whoever owns the nearest one inside.
    pub fn index(&self, cell: CellId) -> usize {
        let [x, z] = [cell.x(), cell.z()].map(|n| n.clamp(0, self.across - 1));
        (z * self.across + x) as usize
    }

    pub fn id(&self, index: usize) -> CellId {
        CellId::at(index as i32 % self.across, index as i32 / self.across)
    }

    /// Cells the margin always reaches to each side; one more if the bit of
    /// the side is set.
    fn hops(&self) -> i32 {
        self.margin / self.grid.side()
    }

    pub fn bin(&self, at: [i32; 2]) -> Bin {
        let own = self.grid.cell_of(at[0], at[1]);
        let low = self.grid.cell_of(at[0] - self.margin, at[1] - self.margin);
        let high = self.grid.cell_of(at[0] + self.margin, at[1] + self.margin);
        let hops = self.hops();
        let bits = [
            own.x() - low.x(),
            high.x() - own.x(),
            own.z() - low.z(),
            high.z() - own.z(),
        ];
        let spot = (0..4).map(|i| u32::from(bits[i] > hops) << i).sum::<u32>();
        self.index(own) as u32 * SPOTS as u32 + spot
    }

    /// Calls `held(server, copies)` for all copies of bodies. `bins` counts
    /// the bodies per [`Bin`].
    pub fn copies(&self, bins: &[u32], owners: &[u16], mut held: impl FnMut(usize, u64)) {
        let far = self.hops() + 1;
        let width = (2 * far + 1) as usize;
        let mut around = vec![0u16; width * width];
        let mut seen: Vec<u16> = Vec::new();
        for (index, spots) in bins.as_chunks::<SPOTS>().0.iter().enumerate() {
            if spots.iter().all(|&n| n == 0) {
                continue;
            }
            let (own, id) = (owners[index], self.id(index));
            for (i, owner) in around.iter_mut().enumerate() {
                let [x, z] = [i % width, i / width].map(|n| n as i32 - far);
                *owner = owners[self.index(CellId::at(id.x() + x, id.z() + z))];
            }
            if around.iter().all(|&o| o == own) {
                continue;
            }
            for (spot, &bodies) in spots.iter().enumerate().filter(|(_, &n)| n > 0) {
                let reach = |side: usize| (far - 1) as usize + (spot >> side & 1);
                let middle = far as usize;
                seen.clear();
                for z in middle - reach(2)..=middle + reach(3) {
                    for x in middle - reach(0)..=middle + reach(1) {
                        let owner = around[z * width + x];
                        if owner != own && !seen.contains(&owner) {
                            seen.push(owner);
                            held(owner as usize, bodies.into());
                        }
                    }
                }
            }
        }
    }
}
