//! Which server owns which cell.

use crate::{CellId, NodeId};
use std::sync::Arc;

/// The assignment of cells to servers: one function of the cell, the same on
/// every server.
///
/// This is the only place that decides it. A hash ring or ranges along a
/// curve ([#27](https://github.com/UnbrokenTechnology/latchengine/issues/27))
/// replace the function and nothing else: the exchange works for any
/// function and any number of servers.
#[derive(Clone)]
pub struct AuthorityMap(Arc<dyn Fn(CellId) -> NodeId + Send + Sync>);

impl AuthorityMap {
    pub fn new(owner: impl Fn(CellId) -> NodeId + Send + Sync + 'static) -> Self {
        Self(Arc::new(owner))
    }

    /// Two servers that share the border x = 0: `west` has the cells at
    /// negative x, `east` the rest.
    pub fn two_cells(west: NodeId, east: NodeId) -> Self {
        Self::new(move |cell| if cell.x() < 0 { west } else { east })
    }

    pub fn owner(&self, cell: CellId) -> NodeId {
        (self.0)(cell)
    }
}
