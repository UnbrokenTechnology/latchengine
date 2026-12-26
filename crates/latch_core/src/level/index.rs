//! Static bounding volume tree. Use visit to query intersecting bounds.
use super::geometry::{Bounds, Solid};

struct Node {
    bounds: Bounds,
    end: usize,
    leaf: Option<usize>,
}
#[derive(Default)]
pub struct Index {
    nodes: Vec<Node>,
    boxes: Vec<Solid>,
}
impl Index {
    /// Build once from solids with unique, stable IDs. An empty index is valid.
    pub fn new(solids: impl IntoIterator<Item = Solid>) -> Self {
        let mut index = Self::default();
        index.rebuild(solids);
        index
    }
    /// As `new`, in the memory of this one.
    pub fn rebuild(&mut self, solids: impl IntoIterator<Item = Solid>) {
        self.nodes.clear();
        self.boxes.clear();
        self.boxes.extend(solids);
        if !self.boxes.is_empty() {
            build(&mut self.nodes, &mut self.boxes, 0);
        }
    }
    /// How many solids fit without asking for memory.
    pub fn capacity(&self) -> usize {
        self.boxes.capacity().min(self.nodes.capacity().div_ceil(2))
    }
    /// Have room for this many solids.
    pub fn reserve(&mut self, count: usize) {
        self.boxes.reserve(count.saturating_sub(self.boxes.len()));
        let nodes = 2 * count;
        self.nodes.reserve(nodes.saturating_sub(self.nodes.len()));
    }
    /// Around everything in it.
    #[cfg(test)]
    pub(crate) fn bounds(&self) -> Bounds {
        self.nodes[0].bounds
    }
    pub fn visit(&self, area: Bounds, mut f: impl FnMut(&Solid)) {
        let mut i = 0;
        while i < self.nodes.len() {
            let node = &self.nodes[i];
            if !node.bounds.overlaps(area) {
                i = node.end;
                continue;
            }
            if let Some(leaf) = node.leaf {
                f(&self.boxes[leaf]);
            }
            i += 1;
        }
    }
}

fn build(nodes: &mut Vec<Node>, boxes: &mut [Solid], start: usize) {
    let bounds = boxes
        .iter()
        .map(|b| b.bounds)
        .reduce(Bounds::include)
        .unwrap();
    let i = nodes.len();
    nodes.push(Node {
        bounds,
        end: 0,
        leaf: (boxes.len() == 1).then_some(start),
    });
    if boxes.len() > 1 {
        let extent = bounds.hi - bounds.lo;
        let axis = if extent.x >= extent.y.max(extent.z) {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        let midpoint = |b: &Solid| b.bounds.lo[axis] + b.bounds.hi[axis];
        let mid = boxes.len() / 2;
        boxes.select_nth_unstable_by(mid, |a, b| {
            midpoint(a).total_cmp(&midpoint(b)).then(a.id.cmp(&b.id))
        });
        let (left, right) = boxes.split_at_mut(mid);
        build(nodes, left, start);
        build(nodes, right, start + mid);
    }
    nodes[i].end = nodes.len();
}
