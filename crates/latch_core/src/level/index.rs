//! Static bounding volume tree. Column tokens only decide when to rebuild.
//! Neither tree shape nor owner/copy placement decides a contact tie.
use super::{
    geometry::{Bounds, Solid},
    LevelBox,
};
use crate::{
    ecs::{Component, World},
    scheduler::SystemError,
    Key,
};
use std::sync::Arc;

struct Node {
    bounds: Bounds,
    end: usize,
    leaf: Option<usize>,
}
#[derive(Default)]
pub(super) struct Index {
    revisions: Vec<(Arc<()>, Arc<()>)>,
    nodes: Vec<Node>,
    boxes: Vec<Solid>,
}
impl Index {
    pub fn refresh(&mut self, world: &World) -> Result<(), SystemError> {
        let ids = world.archetypes_with(LevelBox::id());
        if self.revisions.len() == ids.len()
            && ids.iter().zip(&self.revisions).all(|(&id, old)| {
                let storage = world.storage(id).unwrap();
                Arc::ptr_eq(storage.column(LevelBox::id()).unwrap().revision(), &old.0)
                    && Arc::ptr_eq(storage.column(Key::id()).unwrap().revision(), &old.1)
            })
        {
            return Ok(());
        }
        let mut next = Self::default();
        for &id in ids {
            let storage = world.storage(id).unwrap();
            let column = storage.column(LevelBox::id())?;
            let key_column = storage.column(Key::id())?;
            let keys = key_column.pages_read_typed::<Key>()?;
            let boxes = column.pages_read_typed::<LevelBox>()?;
            for (keys, boxes) in keys.pages().iter().zip(boxes.pages()) {
                next.boxes
                    .extend(keys.iter().zip(*boxes).map(|(&k, &b)| Solid::new(k, b)));
            }
            next.revisions
                .push((column.revision().clone(), key_column.revision().clone()));
        }
        if !next.boxes.is_empty() {
            build(&mut next.nodes, &mut next.boxes, 0);
        }
        *self = next;
        Ok(())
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
            midpoint(a).total_cmp(&midpoint(b)).then(a.key.cmp(&b.key))
        });
        let (left, right) = boxes.split_at_mut(mid);
        build(nodes, left, start);
        build(nodes, right, start + mid);
    }
    nodes[i].end = nodes.len();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ecs::EntityBuilder, level::SCALE};
    use glam::DVec3;

    #[test]
    fn a_static_tree_is_reused_and_only_intersecting_leaves_reach_the_solver() {
        let mut w = World::new();
        for i in 0..1000 {
            let shape = LevelBox::metres([2. * i as f64, 0., 0.], [1.; 3]).unwrap();
            w.spawn(EntityBuilder::new().with(Key(i)).with(shape))
                .unwrap();
        }
        let mut tree = Index::default();
        tree.refresh(&w).unwrap();
        let nodes = tree.nodes.as_ptr();
        tree.refresh(&w).unwrap();
        assert_eq!(tree.nodes.as_ptr(), nodes);
        let mut hits = Vec::new();
        let area = |x| Bounds {
            lo: DVec3::new(x * SCALE, 0., 0.),
            hi: DVec3::new(x * SCALE, 0., 0.),
        };
        tree.visit(area(1001.), |b| hits.push(b.key));
        assert!(hits.is_empty());
        tree.visit(area(1000.), |b| hits.push(b.key));
        assert_eq!(hits, [Key(500)]);
    }
}
