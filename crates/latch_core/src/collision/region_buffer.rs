//! The small buffer one worker solves a region in.

use super::block_grid::BlockGrid;
use super::cell_bins::CellBins;
use super::grain_record::{GrainRecord, AIRBORNE, ASLEEP, FALLING, LANDING};
use super::locked_sleep::locked_motion;
use super::rest_state::next_rest;
use super::motion_bounds::MotionBounds;
use super::region::Region;
use super::region_partition::RegionPartition;
use super::region_reach::{region_reach, RegionReach};
use super::region_window::RegionWindow;
use super::window_gather::gather_halo;
use super::GrainMotion;
use crate::fixed::{from_units, round_to_units, Fixed3};

/// Owned grains (local indices `0..own`), then halo grains whose start cell
/// is in the window (`own..binned`), then fast grains from farther away
/// whose path crosses the window (`binned..`). Copies, read once from the
/// snapshot, solved in place, written out once.
#[derive(Default)]
pub(crate) struct RegionBuffer {
    pub(super) own: usize,
    pub(super) binned: usize,
    pub(super) grid: BlockGrid,
    pub(super) reach: Option<RegionReach>,
    pub(super) start: Vec<[i32; 3]>,
    /// Predicted displacement (velocity plus gravity) over the tick.
    pub(super) disp: Vec<Fixed3>,
    pub(super) speed: Vec<u32>,
    /// Start shift (out of start overlaps) and displacement from the
    /// shifted start: solved for owned grains. Halo grains keep no shift;
    /// a resting one (moving less than `resting_speed`) is assumed to move by
    /// its velocity alone, since its own supports will stop gravity's step,
    /// a moving one by its predicted displacement.
    pub(super) shift: Vec<Fixed3>,
    pub(super) off: Vec<Fixed3>,
    /// Owned grains: velocity out, and displacement the envelope held back
    /// in the last sweep (kept as momentum).
    pub(super) vel: Vec<Fixed3>,
    pub(super) held_back: Vec<Fixed3>,
    /// Velocity read from the snapshot.
    pub(super) stored_vel: Vec<Fixed3>,
    pub(super) rows: Vec<u32>,
    /// Sleeping this tick: a fixed obstacle (no path, not solved), or, if
    /// also `falling`, one that moves by exactly its `disp`.
    pub(super) asleep: Vec<bool>,
    pub(super) falling: Vec<bool>,
    /// Its group of touching grains is in flight (known only with locked
    /// sleeping on).
    pub(super) airborne: Vec<bool>,
    /// Owned grains: rest counter read, and whether the tick ended still.
    pub(super) rest: Vec<u16>,
    pub(super) still: Vec<bool>,
    /// Owned grains with an active contact in the last sweep.
    pub(super) touched: Vec<bool>,
    /// Grains moved by the solver, summed over sweeps.
    pub(super) grain_solves: u64,
    pub(super) window: RegionWindow,
    pub(super) window_cell: Vec<u64>,
    pub(super) bins: CellBins,
    /// Local indices of fast grains (owned or halo).
    pub(super) fast_items: Vec<u32>,
    pub(super) nbr_start: Vec<u32>,
    pub(super) nbrs: Vec<u32>,
    /// EXPERIMENT: scratch of the float-inside kernel, one per float type.
    pub(super) float32: super::float_kernel::FloatWork<f32>,
    pub(super) float64: super::float_kernel::FloatWork<f64>,
}

impl RegionBuffer {
    /// Copy the region's grains, every grain whose start cell is within
    /// reach of them (see `region_reach`), and every fast grain whose path
    /// crosses that window. Returns the number of halo grains.
    pub fn load(
        &mut self,
        partition: &RegionPartition,
        bounds: &MotionBounds,
        region: &Region,
        contact: u32,
        cell_size: i32,
        resting_speed: u32,
    ) -> usize {
        self.clear();
        self.grid = *partition.grid();
        let reach = region_reach(partition, bounds, region, contact, cell_size as u32);
        self.reach = Some(reach);
        self.window = RegionWindow::around(partition.grid(), region, reach.halo_cells);
        let sorted = partition.sorted();
        for record in &sorted[region.start..region.end] {
            self.push_binned(record);
        }
        self.own = region.len();
        let window = self.window;
        gather_halo(partition, region, &window, |record| self.push_binned(record));
        self.binned = self.start.len();
        for &k in bounds.fast() {
            let k = k as usize;
            if (region.start..region.end).contains(&k) {
                continue;
            }
            let record = &sorted[k];
            let in_window = window.local(self.grid.relative(record.cell)).is_some();
            if !in_window && self.path_crosses_window(record, contact, cell_size) {
                self.push(record, u64::MAX);
            }
        }
        for i in self.own..self.start.len() {
            if self.speed[i] <= resting_speed && !self.falling[i] {
                self.off[i] = self.stored_vel[i];
            }
        }
        let fast_speed = bounds.fast_speed();
        self.fast_items.extend((0..self.start.len() as u32).filter(|&i| self.speed[i as usize] > fast_speed));
        self.touched.resize(self.own, false);
        self.still.resize(self.own, false);
        self.held_back.resize(self.own, [0; 3]);
        self.vel.resize(self.own, [0; 3]);
        self.start.len() - self.own
    }

    /// Write the owned grains to `out` (same order as the region's grains):
    /// end position rounded to units and kept inside `walls`, velocity
    /// rounded to the i16 range, rest counter advanced. A sleeping grain
    /// (`records` are the region's grains) is written back unchanged or moved
    /// with its cluster; one that falls asleep now keeps no velocity.
    /// Returns the number asleep after this tick.
    pub fn store(&self, records: &[GrainRecord], out: &mut [GrainMotion], walls: &super::BoxWalls, sleep: &super::SleepParams) -> usize {
        debug_assert_eq!(out.len(), self.own);
        let mut asleep = 0;
        for (i, slot) in out.iter_mut().enumerate() {
            if self.asleep[i] {
                *slot = locked_motion(&records[i], walls);
                asleep += usize::from(records[i].flags & LANDING == 0);
                continue;
            }
            let rest = next_rest(self.rest[i], self.still[i], sleep);
            let pos = [0, 1, 2].map(|a| {
                let end = i64::from(self.start[i][a]) + round_to_units(self.shift[i][a] + self.off[i][a]);
                end.clamp(i64::from(walls.min[a]), i64::from(walls.max[a])) as i32
            });
            let falls_asleep = sleep.ticks > 0 && rest >= sleep.ticks;
            let vel = if falls_asleep {
                [0; 3]
            } else {
                self.vel[i].map(|v| round_to_units(v).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16)
            };
            asleep += usize::from(falls_asleep);
            *slot = GrainMotion { pos, vel, rest };
        }
        asleep
    }

    fn clear(&mut self) {
        self.own = 0;
        self.binned = 0;
        self.start.clear();
        self.disp.clear();
        self.speed.clear();
        self.shift.clear();
        self.off.clear();
        self.vel.clear();
        self.held_back.clear();
        self.stored_vel.clear();
        self.rows.clear();
        self.asleep.clear();
        self.falling.clear();
        self.airborne.clear();
        self.grain_solves = 0;
        self.rest.clear();
        self.still.clear();
        self.touched.clear();
        self.window_cell.clear();
        self.fast_items.clear();
        self.nbr_start.clear();
        self.nbrs.clear();
    }

    fn push_binned(&mut self, record: &GrainRecord) {
        let local = self.window.local(self.grid.relative(record.cell));
        let local = local.expect("gathered grains lie inside the window");
        self.push(record, self.window.index(local));
    }

    fn push(&mut self, record: &GrainRecord, window_cell: u64) {
        let disp = from_units(record.disp);
        self.window_cell.push(window_cell);
        self.start.push(record.motion.pos);
        self.disp.push(disp);
        self.speed.push(record.speed);
        self.shift.push([0; 3]);
        self.off.push(disp);
        self.stored_vel.push(from_units(record.motion.vel.map(i32::from)));
        self.rows.push(record.row);
        self.asleep.push(record.flags & ASLEEP != 0);
        self.falling.push(record.flags & FALLING != 0);
        self.airborne.push(record.flags & AIRBORNE != 0);
        self.rest.push(record.motion.rest);
    }

    /// The fast grain's path, grown by `contact`, overlaps the window's cells.
    fn path_crosses_window(&self, record: &GrainRecord, contact: u32, cell_size: i32) -> bool {
        let lo = self.grid.relative_cell_of(path_corner(record, -i64::from(contact)), cell_size);
        let hi = self.grid.relative_cell_of(path_corner(record, i64::from(contact)), cell_size);
        let w = &self.window;
        (0..3).all(|a| hi[a] >= w.origin[a] && lo[a] < w.origin[a] + w.dims[a] as i64)
    }
}

/// Low (`grow < 0`) or high corner of a grain's path box grown by `|grow|`.
fn path_corner(record: &GrainRecord, grow: i64) -> [i64; 3] {
    [0, 1, 2].map(|a| {
        let (p, d) = (i64::from(record.motion.pos[a]), i64::from(record.disp[a]));
        if grow < 0 { p.min(p + d) + grow } else { p.max(p + d) + grow }
    })
}
