use super::radix_sort::{sort_runs, SortScratch};
use super::{Distance, Limits, Located, LookRange, Near, QueryView, ViewSource};
use crate::collision::DisjointWriter;
use crate::ecs::ColumnError;
use crate::{Key, Position};
use rayon::prelude::*;

const CHUNK: usize = 16_384;

/// Cubic cells of one size, for "what is near": the default view for
/// entities of similar size that move every tick. In a flat world it is a
/// 2D grid by itself.
///
/// Entities lie in one flat array sorted by cell. The cells of the world
/// repeat over a table with about one place per entity, so memory follows
/// the number of entities, not the size of the world. What shares a place
/// with a cell without being in it is told apart by its position.
pub struct SpatialGrid {
    cell: u32,
    items: Vec<Item>,
    /// `items[starts[p]..starts[p + 1]]` is what lies in place `p`.
    starts: Vec<u32>,
    scratch: SortScratch<Item>,
    /// Corners of the box that holds all entities.
    lo: [i32; 3],
    hi: [i32; 3],
    /// Bits of the table along x, y and z.
    bits: [u32; 3],
    /// Do two cells share a place?
    shared: bool,
    limits: Option<Limits>,
}

#[derive(Clone, Copy, Default)]
struct Item {
    at: [i32; 3],
    place: u32,
    key: Key,
}

impl SpatialGrid {
    /// Cells of `cell` engine units (at least 1). Best is about the radius
    /// that is asked for most.
    pub fn new(cell: u32) -> Self {
        Self {
            cell: cell.max(1),
            items: Vec::new(),
            starts: Vec::new(),
            scratch: SortScratch::default(),
            lo: [0; 3],
            hi: [0; 3],
            bits: [0; 3],
            shared: false,
            limits: None,
        }
    }

    /// Number of entities.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Call `f` for every entity whose center is within `distance` of `point`
    /// (the one that asks is among them), by cell (z, y, x), then key. The
    /// order is the same on every server.
    ///
    /// A distance of many cells is slow; if it covers more cells than there
    /// are entities, all are looked at and memory is allocated.
    pub fn for_each_near<R: LookRange>(
        &self,
        point: Position,
        distance: Distance<R>,
        f: impl FnMut(Near),
    ) {
        Limits::check_look(self.limits, R::LIMIT);
        self.visit(point, distance.units(), f);
    }

    fn visit(&self, point: Position, radius: i32, mut f: impl FnMut(Near)) {
        if radius < 0 || self.items.is_empty() {
            return;
        }
        let point = [point.x, point.y, point.z];
        let (mut first, mut last) = ([0u32; 3], [0u32; 3]);
        for i in 0..3 {
            let lo = point[i].saturating_sub(radius).max(self.lo[i]);
            let hi = point[i].saturating_add(radius).min(self.hi[i]);
            if lo > hi {
                return;
            }
            (first[i], last[i]) = (cell_of(lo, self.cell), cell_of(hi, self.cell));
        }
        let cells: u128 = (0..3).map(|i| u128::from(last[i] - first[i]) + 1).product();
        if cells > 2 * self.items.len() as u128 + 64 {
            return self.scan(point, radius, f);
        }
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    let place = place_of([x, y, z], self.bits) as usize;
                    let (from, to) = (self.starts[place], self.starts[place + 1]);
                    for item in &self.items[from as usize..to as usize] {
                        if let Some(near) = item.near(point, radius) {
                            if !self.shared || self.cells_of(item) == [x, y, z] {
                                f(near);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The entity whose center is closest to `point`, at most `distance` away,
    /// among those `accept` lets through. The smallest key of several.
    pub fn nearest<R: LookRange>(
        &self,
        point: Position,
        distance: Distance<R>,
        accept: impl Fn(Key) -> bool,
    ) -> Option<Near> {
        let mut best: Option<Near> = None;
        self.for_each_near(point, distance, |near| {
            let rank = |n: &Near| (n.distance_squared, n.key);
            if best.is_none_or(|b| rank(&near) < rank(&b)) && accept(near.key) {
                best = Some(near);
            }
        });
        best
    }

    fn scan(&self, point: [i32; 3], radius: i32, mut f: impl FnMut(Near)) {
        let mut found: Vec<_> = self
            .items
            .iter()
            .filter_map(|item| {
                let [x, y, z] = self.cells_of(item);
                Some(((z, y, x, item.key), item.near(point, radius)?))
            })
            .collect();
        found.sort_unstable_by_key(|(order, _)| *order);
        found.into_iter().for_each(|(_, near)| f(near));
    }

    fn cells_of(&self, item: &Item) -> [u32; 3] {
        item.at.map(|v| cell_of(v, self.cell))
    }

    /// Size the table: about one place per entity, shared out over the axes
    /// by how many cells each spans.
    fn fit(&mut self) {
        let items = &self.items;
        let none = ([i32::MAX; 3], [i32::MIN; 3]);
        let join = |a: ([i32; 3], [i32; 3]), b: ([i32; 3], [i32; 3])| {
            (
                std::array::from_fn(|i| a.0[i].min(b.0[i])),
                std::array::from_fn(|i| a.1[i].max(b.1[i])),
            )
        };
        (self.lo, self.hi) = items
            .par_chunks(CHUNK)
            .map(|chunk| {
                chunk
                    .iter()
                    .fold(none, |b, item| join(b, (item.at, item.at)))
            })
            .reduce(|| none, join);
        let spans: [u64; 3] = std::array::from_fn(|i| {
            if items.is_empty() {
                return 1;
            }
            u64::from(cell_of(self.hi[i], self.cell) - cell_of(self.lo[i], self.cell)) + 1
        });
        let need = spans.map(|cells| cells.next_power_of_two().trailing_zeros());
        self.bits = need;
        let most = items.len().next_power_of_two().trailing_zeros();
        while self.bits.iter().sum::<u32>() > most {
            let widest = (0..3).max_by_key(|&i| self.bits[i]).unwrap_or(0);
            self.bits[widest] -= 1;
        }
        self.shared = self.bits != need;
    }

    fn fill_starts(&mut self) {
        let places = 1usize << self.bits.iter().sum::<u32>();
        self.starts.resize(places + 1, 0);
        let items = &self.items;
        let starts = DisjointWriter::new(&mut self.starts);
        let place = |i: usize| items[i].place as usize;
        items
            .par_chunks(CHUNK)
            .enumerate()
            .for_each(|(chunk, part)| {
                for i in chunk * CHUNK..chunk * CHUNK + part.len() {
                    let after = if i == 0 { 0 } else { place(i - 1) + 1 };
                    for p in after..=place(i) {
                        // SAFETY: places ascend, so the ranges from after the
                        // place before to the own one do not overlap.
                        unsafe { starts.write(p, i as u32) };
                    }
                }
            });
        let after = items.last().map_or(0, |item| item.place as usize + 1);
        self.starts[after..].fill(items.len() as u32);
    }
}

impl Item {
    #[inline]
    fn near(&self, point: [i32; 3], radius: i32) -> Option<Near> {
        let away: [u32; 3] = std::array::from_fn(|i| self.at[i].abs_diff(point[i]));
        // Each is below 2^31 then, so the squares fit 64 bits.
        if away.iter().any(|&a| a > radius as u32) {
            return None;
        }
        let squared: u64 = away.iter().map(|&a| u64::from(a) * u64::from(a)).sum();
        let [x, y, z] = self.at;
        (squared <= u64::from(radius as u32).pow(2)).then_some(Near {
            key: self.key,
            position: Position { x, y, z },
            distance_squared: u128::from(squared),
        })
    }
}

/// Cells are counted from the lowest coordinate there is, never from the
/// entities, so they are the same on every server.
#[inline]
fn cell_of(v: i32, cell: u32) -> u32 {
    (v as u32 ^ 0x8000_0000) / cell
}

#[inline]
fn place_of(cell: [u32; 3], bits: [u32; 3]) -> u32 {
    let low = |i: usize| cell[i] & ((1u64 << bits[i]) - 1) as u32;
    low(0) | low(1) << bits[0] | (u64::from(low(2)) << (bits[0] + bits[1])) as u32
}

impl<T: Located> QueryView<T> for SpatialGrid {
    fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError> {
        self.limits = source.limits();
        source.gather::<T, _>(&mut self.items, |rows, out| {
            let places = rows.read::<T>()?.unwrap_or(&[]);
            for ((item, place), &key) in out.iter_mut().zip(places).zip(rows.keys()?) {
                let p = place.position();
                *item = Item {
                    at: [p.x, p.y, p.z],
                    place: 0,
                    key,
                };
            }
            Ok(())
        })?;
        self.fit();
        let (cell, bits) = (self.cell, self.bits);
        self.items
            .par_iter_mut()
            .with_min_len(4096)
            .for_each(|item| item.place = place_of(item.at.map(|v| cell_of(v, cell)), bits));
        self.scratch
            .sort(&mut self.items, |item| u64::from(item.place));
        sort_runs(
            &mut self.items,
            |item| u64::from(item.place),
            |item| item.key.0,
        );
        self.fill_starts();
        Ok(())
    }
}
