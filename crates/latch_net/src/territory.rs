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
type SortTable = fn(&Sorter, &ArchetypeStorage) -> Result<TableRows, SimError>;

/// Rows of one table by the server (its place in the node list) they go to.
#[derive(Default)]
struct TableRows {
    handed: Vec<(usize, usize)>,
    copied: Vec<(usize, usize)>,
}

/// Rows to send, per server in the order of the node list.
pub(crate) struct Sorted {
    /// Entities that server owns from now on.
    pub handed: Vec<Rows>,
    /// Entities that server needs a copy of. This server's own entry holds
    /// what it hands over and still needs to see.
    pub copied: Vec<Rows>,
}
pub(crate) type Rows = Vec<(ArchetypeId, Vec<usize>)>;

impl Territory {
    /// Cells of 192 m, and entities placed by `Position` or `LevelBox`.
    ///
    /// `margin` (engine units) is how far from an entity its systems look
    /// or feel anything at the start of a tick. For bodies that collide it
    /// is `RegionResolver::copy_distance` for the widest and the fastest
    /// body in the world. Too small a margin makes the servers differ from
    /// one server. Only query views notice, in debug builds.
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

    pub(crate) fn margin(&self) -> u32 {
        self.margin.unsigned_abs()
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
        [(place.x, place.reach[0]), (place.z, place.reach[1])].map(|(centre, reach)| {
            let (centre, far) = (i64::from(centre), i64::from(reach) + i64::from(self.margin));
            (centre - far, centre + far)
        })
    }

    /// Servers other than the owner that hold a copy of the owned `key`.
    pub(crate) fn copy_holders(&self, sim: &Simulation, key: Key, visit: impl FnMut(NodeId)) {
        // The first reader decides, as in `sort`.
        if let Some(place) = self.readers.iter().find_map(|r| (r.get)(sim, key)) {
            self.near(place, visit);
        }
    }

    /// Sort everything `world` holds. `nodes[me]` is this server.
    pub(crate) fn sort(
        &self,
        world: &World,
        nodes: &[NodeId],
        me: usize,
    ) -> Result<Sorted, SimError> {
        let sorter = Sorter {
            territory: self,
            nodes,
            me,
        };
        let mut sorted = Sorted {
            handed: vec![Vec::new(); nodes.len()],
            copied: vec![Vec::new(); nodes.len()],
        };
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
            let rows = (reader.sort)(&sorter, storage)?;
            for (from, to) in [
                (rows.handed, &mut sorted.handed),
                (rows.copied, &mut sorted.copied),
            ] {
                let mut by_node = vec![Vec::new(); nodes.len()];
                for (node, row) in from {
                    by_node[node].push(row);
                }
                for (rows, to) in by_node.into_iter().zip(to) {
                    if !rows.is_empty() {
                        to.push((id, rows));
                    }
                }
            }
        }
        Ok(sorted)
    }
}

/// Rows looked at by one worker at a time.
const TILE: usize = 4096;

struct Sorter<'a> {
    territory: &'a Territory,
    nodes: &'a [NodeId],
    me: usize,
}

fn sort_table<P: Placed>(
    sorter: &Sorter,
    storage: &ArchetypeStorage,
) -> Result<TableRows, SimError> {
    let places = storage.column(P::id())?.pages_read_typed::<P>()?;
    let mut tiles = Vec::new();
    let mut start = 0;
    for page in places.pages() {
        for tile in page.chunks(TILE) {
            tiles.push((start, tile));
            start += tile.len();
        }
    }
    let sort = |&(start, tile): &(usize, &[P])| sorter.sort_tile(start, tile);
    // In the order of the rows, whichever worker is done first.
    let parts: Vec<_> = if tiles.len() > 1 {
        tiles.par_iter().map(sort).collect::<Result<_, _>>()?
    } else {
        tiles.iter().map(sort).collect::<Result<_, _>>()?
    };
    let mut all = TableRows::default();
    for part in parts {
        all.handed.extend(part.handed);
        all.copied.extend(part.copied);
    }
    Ok(all)
}

impl Sorter<'_> {
    fn sort_tile<P: Placed>(&self, start: usize, tile: &[P]) -> Result<TableRows, SimError> {
        let mut rows = TableRows::default();
        let mut near = Vec::new();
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
                rows.handed.push((owner, row));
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
            rows.copied.extend(near.iter().map(|&node| (node, row)));
        }
        Ok(rows)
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
