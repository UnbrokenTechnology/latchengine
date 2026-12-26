//! Who owns what, and who needs a copy of it.

use crate::authority::AuthorityMap;
use crate::cell::CellGrid;
use crate::placed::{Place, Placed};
use crate::{CellId, NodeId};
use latch_core::ecs::{ArchetypeId, ArchetypeStorage, Component, World};
use latch_core::scheduler::{SimError, Simulation};
use latch_core::{Key, LevelBox, Position};
use rayon::prelude::*;

/// How the world is split: the grid, the owner of each cell, and how far
/// across a border the systems of a server look. The same on every server.
///
/// An entity belongs to the server that owns the cell it is in. A server
/// gets a copy of every entity of another one that is within the margin of
/// any cell it owns. As it owns nothing outside its cells, it then has
/// everything within the margin of everything it owns.
#[derive(Clone)]
pub struct Territory {
    grid: CellGrid,
    owners: AuthorityMap,
    margin: i32,
    readers: Vec<Reader>,
}

#[derive(Clone, Copy)]
struct Reader {
    component: fn() -> u32,
    get: fn(&Simulation, Key) -> Option<Place>,
    sort: SortTable,
}
type SortTable = fn(&Sorter, &ArchetypeStorage, &mut Vec<TileRows>) -> Result<usize, SimError>;

/// Rows of one tile by the server (its place in the node list) they go to.
#[derive(Default)]
struct TileRows {
    handed: Vec<(usize, usize)>,
    copied: Vec<(usize, usize)>,
    /// Servers near the row looked at.
    near: Vec<usize>,
}

/// Rows to send, per server in the order of the node list. Kept from tick to
/// tick for its memory: a table without rows to send stays with an empty list.
#[derive(Default)]
pub(crate) struct Sorted {
    /// Entities that server owns from now on.
    pub handed: Vec<Rows>,
    /// Entities that server needs a copy of. This server's own entry holds
    /// what it hands over and still needs to see.
    pub copied: Vec<Rows>,
    tiles: Vec<TileRows>,
}
/// By ascending archetype.
pub(crate) type Rows = Vec<(ArchetypeId, Vec<usize>)>;

impl Territory {
    /// Cells of 192 m, and entities placed by `Position` or `LevelBox`.
    ///
    /// `margin` (engine units) is how far from an entity its systems look
    /// or feel anything at the start of a tick: at least `MARGIN` of the
    /// game's [`WorldLimits`](latch_core::ecs::query::WorldLimits) if a
    /// system queries a view, or the first step is refused. For bodies that
    /// collide it is `RegionResolver::copy_distance` for the widest and the
    /// fastest body in the world, which nobody checks. Too small a margin
    /// makes the servers differ from one server.
    pub fn new(owners: AuthorityMap, margin: u32) -> Self {
        Self {
            grid: CellGrid::default(),
            owners,
            margin: i32::try_from(margin).unwrap_or(i32::MAX),
            readers: Vec::new(),
        }
        .placed_by::<Position>()
        .placed_by::<LevelBox>()
    }

    pub fn with_grid(mut self, grid: CellGrid) -> Self {
        self.grid = grid;
        self
    }

    /// Entities with a `P` are where it says. The first such component
    /// named counts for an entity with several.
    pub fn placed_by<P: Placed>(mut self) -> Self {
        self.readers.push(Reader {
            component: P::id,
            get: |sim, key| sim.get::<P>(key).map(|p| p.place()),
            sort: sort_table::<P>,
        });
        self
    }

    /// What two servers must have in common (the owners cannot be compared).
    pub(crate) fn terms(&self) -> (i32, i32) {
        (self.grid.side(), self.margin)
    }

    /// Do the copies reach as far as the systems of the game look?
    pub(crate) fn check_margin(&self, sim: &Simulation) -> Result<(), SimError> {
        let margin = self.margin.unsigned_abs();
        match sim.limits().map(|limits| limits.margin()) {
            Some(needed) if margin < needed => {
                Err(ExchangeError::MarginTooSmall { margin, needed }.into())
            }
            _ => Ok(()),
        }
    }

    /// The server an entity at this place belongs to.
    pub fn owner(&self, place: Place) -> NodeId {
        self.owners.owner(self.grid.cell_of(place.x, place.z))
    }

    /// Every server that owns a cell within the margin of this place, each
    /// at least once.
    fn near(&self, place: Place, mut visit: impl FnMut(NodeId)) {
        let reach = self.span(place);
        let cells = |axis: usize| {
            let (lo, hi): (i64, i64) = reach[axis];
            let clamp = |v: i64| v.clamp(i32::MIN.into(), i32::MAX.into()) as i32;
            let side = self.grid.side();
            clamp(lo).div_euclid(side)..=clamp(hi).div_euclid(side)
        };
        let mut last = None;
        for z in cells(1) {
            for x in cells(0) {
                let owner = self.owners.owner(CellId::at(x, z));
                if last.replace(owner) != Some(owner) {
                    visit(owner);
                }
            }
        }
    }

    /// The square within the margin of a place, both ends included.
    fn span(&self, place: Place) -> [(i64, i64); 2] {
        [(place.x, place.reach[0]), (place.z, place.reach[1])].map(|(center, reach)| {
            let (center, far) = (i64::from(center), i64::from(reach) + i64::from(self.margin));
            (center - far, center + far)
        })
    }

    /// Servers other than the owner that hold a copy of the owned `key`.
    pub(crate) fn copy_holders(&self, sim: &Simulation, key: Key, visit: impl FnMut(NodeId)) {
        // The first reader decides, as in `sort`.
        if let Some(place) = self.readers.iter().find_map(|r| (r.get)(sim, key)) {
            self.near(place, visit);
        }
    }

    /// Sort everything `world` holds into `sorted`, which held something
    /// else before. `nodes[me]` is this server.
    pub(crate) fn sort(
        &self,
        world: &World,
        nodes: &[NodeId],
        me: usize,
        sorted: &mut Sorted,
    ) -> Result<(), SimError> {
        let sorter = Sorter {
            territory: self,
            nodes,
            me,
        };
        for to in [&mut sorted.handed, &mut sorted.copied] {
            to.resize_with(nodes.len(), Vec::new);
            to.iter_mut().flatten().for_each(|(_, rows)| rows.clear());
        }
        for (id, storage) in world.archetypes() {
            if storage.is_empty() {
                continue;
            }
            let layout = &storage.plan().layout;
            let mut readers = self.readers.iter();
            let Some(reader) = readers.find(|r| layout.contains((r.component)())) else {
                let keys = storage.column(Key::id())?;
                let key = keys.slice_read_typed::<Key>(0..1)?[0];
                return Err(ExchangeError::NoPlace { key }.into());
            };
            let used = (reader.sort)(&sorter, storage, &mut sorted.tiles)?;
            // In the order of the rows, whichever worker was done first.
            for tile in &sorted.tiles[..used] {
                for run in tile.handed.chunk_by(|a, b| a.0 == b.0) {
                    let to = rows_of(&mut sorted.handed[run[0].0], id);
                    to.extend(run.iter().map(|&(_, row)| row));
                }
                for run in tile.copied.chunk_by(|a, b| a.0 == b.0) {
                    let to = rows_of(&mut sorted.copied[run[0].0], id);
                    to.extend(run.iter().map(|&(_, row)| row));
                }
            }
        }
        Ok(())
    }
}

fn rows_of(rows: &mut Rows, archetype: ArchetypeId) -> &mut Vec<usize> {
    let at = match rows.binary_search_by_key(&archetype, |(id, _)| *id) {
        Ok(at) => at,
        Err(at) => {
            rows.insert(at, (archetype, Vec::new()));
            at
        }
    };
    &mut rows[at].1
}

/// Rows looked at by one worker at a time.
const TILE: usize = 4096;

struct Sorter<'a> {
    territory: &'a Territory,
    nodes: &'a [NodeId],
    me: usize,
}

/// Sort the rows of one table into the first of `tiles`. Returns how many.
fn sort_table<P: Placed>(
    sorter: &Sorter,
    storage: &ArchetypeStorage,
    tiles: &mut Vec<TileRows>,
) -> Result<usize, SimError> {
    let places = storage.column(P::id())?;
    let per_page = places.rows_per_page().div_ceil(TILE);
    let used = places.page_count() * per_page;
    if tiles.len() < used {
        tiles.resize_with(used, TileRows::default);
    }
    let sort = |(index, tile): (usize, &mut TileRows)| {
        tile.handed.clear();
        tile.copied.clear();
        let page = places.page_range(index / per_page);
        let start = page.start + index % per_page * TILE;
        let end = (start + TILE).min(page.end);
        if start >= end {
            return Ok(());
        }
        sorter.sort_tile(start, places.slice_read_typed::<P>(start..end)?, tile)
    };
    let tiles = &mut tiles[..used];
    if used > 1 {
        tiles.par_iter_mut().enumerate().try_for_each(sort)?;
    } else {
        tiles.iter_mut().enumerate().try_for_each(sort)?;
    }
    Ok(used)
}

impl Sorter<'_> {
    fn sort_tile<P: Placed>(
        &self,
        start: usize,
        tile: &[P],
        rows: &mut TileRows,
    ) -> Result<(), SimError> {
        let TileRows {
            handed,
            copied,
            near,
        } = rows;
        // The cell looked at last. Nearly all rows are inside a cell of this
        // server, farther than the margin from its edges: nothing to do.
        let mut span = [(i64::MAX, i64::MIN); 2];
        let mut mine = false;
        for (i, placed) in tile.iter().enumerate() {
            let (row, place) = (start + i, placed.place());
            let reach = self.territory.span(place);
            let inside =
                |axis: usize| reach[axis].0 >= span[axis].0 && reach[axis].1 < span[axis].1;
            if mine && inside(0) && inside(1) {
                continue;
            }
            let cell = self.territory.grid.cell_of(place.x, place.z);
            span = self.territory.grid.span(cell);
            let owner = self.index(self.territory.owners.owner(cell), cell)?;
            mine = owner == self.me;
            if !mine {
                handed.push((owner, row));
            }
            near.clear();
            let mut unknown = None;
            self.territory
                .near(place, |node| match self.nodes.binary_search(&node) {
                    Ok(index) if index != owner && !near.contains(&index) => near.push(index),
                    Ok(_) => {}
                    Err(_) => unknown = Some(node),
                });
            if let Some(node) = unknown {
                return Err(ExchangeError::NoServer { node, cell }.into());
            }
            copied.extend(near.iter().map(|&node| (node, row)));
        }
        Ok(())
    }

    fn index(&self, node: NodeId, cell: CellId) -> Result<usize, SimError> {
        let found = self.nodes.binary_search(&node);
        found.map_err(|_| ExchangeError::NoServer { node, cell }.into())
    }
}

/// Why servers cannot go on together.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExchangeError {
    #[error(
        "entity {key:?} has no component that says where it is, so no server can own it \
         (see Territory::placed_by; links between entities are not supported yet)"
    )]
    NoPlace { key: Key },
    #[error("{node:?} owns a cell at or next to {cell:?}, but is not one of the servers")]
    NoServer { node: NodeId, cell: CellId },
    #[error(
        "{node:?} splits the world differently: (cell side, margin) {theirs:?}, here {ours:?}"
    )]
    OtherTerms {
        node: NodeId,
        ours: (i32, i32),
        theirs: (i32, i32),
    },
    #[error(
        "the border margin is {margin} units, but the systems of this game need {needed}: give \
         Territory::new the MARGIN of its WorldLimits, or state smaller ones with \
         Schedule::with_limits"
    )]
    MarginTooSmall { margin: u32, needed: u32 },
    #[error("{node:?} sent a packet out of turn at tick {tick}")]
    OutOfTurn { node: NodeId, tick: u64 },
    #[error("no word from {node:?} for {millis} ms at tick {tick}")]
    Silent {
        node: NodeId,
        tick: u64,
        millis: u64,
    },
}

impl From<ExchangeError> for SimError {
    fn from(error: ExchangeError) -> Self {
        SimError::Exchange(Box::new(error))
    }
}
