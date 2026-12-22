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
        let mut boxes: Vec<_> = solids.into_iter().collect();
        let mut nodes = Vec::new();
        if !boxes.is_empty() {
            build(&mut nodes, &mut boxes, 0);
        }
        Self { nodes, boxes }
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
        let extent = [0, 1, 2].map(|k| bounds.hi[k] - bounds.lo[k]);
        let axis = if extent[0] >= extent[1].max(extent[2]) {
            0
        } else if extent[1] >= extent[2] {
            1
        } else {
            2
        };
        let midpoint = |b: &Solid| b.bounds.lo[axis] + b.bounds.hi[axis];
        let mid = boxes.len() / 2;
        boxes.select_nth_unstable_by_key(mid, |b| (midpoint(b), b.id));
        let (left, right) = boxes.split_at_mut(mid);
        build(nodes, left, start);
        build(nodes, right, start + mid);
    }
    nodes[i].end = nodes.len();
}
