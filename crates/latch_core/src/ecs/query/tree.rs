//! Linear bounding volume hierarchy: shapes in Morton order, with the bounds
//! of every 8 neighbours, of every 4 of those, and so on. A node's children
//! follow from its number, so there are no pointers to build or chase.

use super::bounds::Bounds;
use super::leaf::Leaf;
use super::radix_sort::{sort_runs, SortScratch};
use super::Ray;
use crate::Key;
use rayon::prelude::*;

/// Shapes per node of the lowest level, and nodes per node above.
const LEAF: usize = 8;
const FAN: usize = 4;
/// Levels needed for 2^32 shapes.
const LEVELS: usize = 17;
/// Nodes under this many are not worth sharing out.
const SERIAL: usize = 1024;

pub(super) struct Tree<L> {
    /// Sorted by Morton code of the centre, then key: an order that does not
    /// depend on which other entities are here.
    leaves: Vec<L>,
    /// All levels, lowest first.
    nodes: Vec<Bounds>,
    /// Where each level starts, and the end of the last.
    starts: [usize; LEVELS + 1],
    levels: usize,
    gathered: Vec<L>,
    order: Vec<(u64, u32)>,
    scratch: SortScratch<(u64, u32)>,
}

impl<L: Leaf> Default for Tree<L> {
    fn default() -> Self {
        Self {
            leaves: Vec::new(),
            nodes: Vec::new(),
            starts: [0; LEVELS + 1],
            levels: 0,
            gathered: Vec::new(),
            order: Vec::new(),
            scratch: SortScratch::default(),
        }
    }
}

impl<L: Leaf> Tree<L> {
    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    pub fn leaves(&self) -> &[L] {
        &self.leaves
    }

    /// Fill the shapes with `gather`, in any order, and build the tree.
    pub fn build<E>(&mut self, gather: impl FnOnce(&mut Vec<L>) -> Result<(), E>) -> Result<(), E> {
        gather(&mut self.gathered)?;
        let gathered = &self.gathered;
        self.order.resize(gathered.len(), (0, 0));
        self.order
            .par_iter_mut()
            .with_min_len(SERIAL)
            .enumerate()
            .for_each(|(i, slot)| *slot = (morton(gathered[i].center()), i as u32));
        self.scratch.sort(&mut self.order, |slot| slot.0);
        sort_runs(
            &mut self.order,
            |slot| slot.0,
            |slot| gathered[slot.1 as usize].key().0,
        );
        self.leaves.resize(gathered.len(), L::default());
        self.leaves
            .par_iter_mut()
            .with_min_len(SERIAL)
            .zip(&self.order)
            .for_each(|(leaf, slot)| *leaf = gathered[slot.1 as usize]);
        self.build_nodes();
        Ok(())
    }

    fn build_nodes(&mut self) {
        let (mut width, mut total) = (self.leaves.len().div_ceil(LEAF), 0);
        self.levels = 0;
        self.starts[0] = 0;
        while width > 0 {
            total += width;
            self.levels += 1;
            self.starts[self.levels] = total;
            width = if width == 1 { 0 } else { width.div_ceil(FAN) };
        }
        self.nodes.resize(total, Bounds::default());
        for level in 0..self.levels {
            let (below, here) = self.nodes.split_at_mut(self.starts[level]);
            let here = &mut here[..self.starts[level + 1] - self.starts[level]];
            let here = here.par_iter_mut().with_min_len(SERIAL);
            if level == 0 {
                here.zip(self.leaves.par_chunks(LEAF))
                    .for_each(|(node, leaves)| {
                        *node = leaves
                            .iter()
                            .fold(Bounds::default(), |b, l| b.union(l.bounds()));
                    });
            } else {
                let children = &below[self.starts[level - 1]..];
                here.zip(children.par_chunks(FAN))
                    .for_each(|(node, children)| {
                        *node = children.iter().fold(Bounds::default(), |b, c| b.union(*c));
                    });
            }
        }
    }

    /// The first shape on the ray that `accept` lets through: smallest step,
    /// then smallest key. Only what is better than `best` counts.
    pub fn first_hit(
        &self,
        ray: &Ray,
        mut best: Option<(i64, Key)>,
        accept: &impl Fn(Key) -> bool,
    ) -> Option<(i64, Key)> {
        let mut stack = Stack::new();
        if self.levels > 0 {
            let root = self.starts[self.levels - 1];
            if let Some((enter, _)) = ray.span(&self.nodes[root]) {
                stack.push((self.levels - 1, 0, enter));
            }
        }
        while let Some((level, node, enter)) = stack.pop() {
            if best.is_some_and(|(step, _)| enter > step) {
                continue;
            }
            if level > 0 {
                let mut found = [(0usize, 0i64); FAN];
                let mut count = 0;
                for (child, bounds) in self.children(level, node) {
                    let Some((enter, _)) = ray.span(bounds) else {
                        continue;
                    };
                    // Farthest first, so that the nearest is popped first.
                    let mut at = count;
                    while at > 0 && found[at - 1].1 < enter {
                        found[at] = found[at - 1];
                        at -= 1;
                    }
                    found[at] = (child, enter);
                    count += 1;
                }
                for &(child, enter) in &found[..count] {
                    stack.push((level - 1, child, enter));
                }
                continue;
            }
            for leaf in self.leaves_of(node) {
                let Some((enter, _)) = ray.span(&leaf.bounds()) else {
                    continue;
                };
                if best.is_some_and(|(step, _)| enter > step) || !accept(leaf.key()) {
                    continue;
                }
                if let Some(step) = leaf.first_hit(ray, enter) {
                    let hit = (step, leaf.key());
                    if best.is_none_or(|b| hit < b) {
                        best = Some(hit);
                    }
                }
            }
        }
        best
    }

    /// Every shape the ray meets, in the order of the leaves.
    pub fn hits(&self, ray: &Ray, mut f: impl FnMut(i64, Key)) {
        self.walk(
            |bounds| ray.span(bounds).is_some(),
            |leaf| {
                if let Some((enter, _)) = ray.span(&leaf.bounds()) {
                    if let Some(step) = leaf.first_hit(ray, enter) {
                        f(step, leaf.key());
                    }
                }
            },
        );
    }

    /// Every shape within `reach` of `point`, in the order of the leaves.
    pub fn near(&self, point: [i32; 3], reach: i32, mut f: impl FnMut(&L)) {
        self.walk(
            |bounds| bounds.within(point, reach),
            |leaf| {
                if leaf.touches(point, reach) {
                    f(leaf);
                }
            },
        );
    }

    /// Every leaf under nodes that `enter` lets through, in order.
    fn walk(&self, enter: impl Fn(&Bounds) -> bool, mut f: impl FnMut(&L)) {
        let mut stack = Stack::new();
        if self.levels > 0 && enter(&self.nodes[self.starts[self.levels - 1]]) {
            stack.push((self.levels - 1, 0, 0));
        }
        while let Some((level, node, _)) = stack.pop() {
            if level == 0 {
                self.leaves_of(node).iter().for_each(&mut f);
                continue;
            }
            for (child, bounds) in self.children(level, node).rev() {
                if enter(bounds) {
                    stack.push((level - 1, child, 0));
                }
            }
        }
    }

    /// Number and bounds of each child of a node above the lowest level.
    fn children(
        &self,
        level: usize,
        node: usize,
    ) -> impl DoubleEndedIterator<Item = (usize, &Bounds)> {
        let below = &self.nodes[self.starts[level - 1]..self.starts[level]];
        let first = node * FAN;
        let children = &below[first..below.len().min(first + FAN)];
        children
            .iter()
            .enumerate()
            .map(move |(i, b)| (first + i, b))
    }

    fn leaves_of(&self, node: usize) -> &[L] {
        let first = node * LEAF;
        &self.leaves[first..self.leaves.len().min(first + LEAF)]
    }
}

/// Nodes still to visit (level, number, first step). Each level adds at most
/// `FAN` and takes one, so it never fills up.
struct Stack {
    nodes: [(usize, usize, i64); FAN * LEVELS],
    len: usize,
}

impl Stack {
    fn new() -> Self {
        Self {
            nodes: [(0, 0, 0); FAN * LEVELS],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, node: (usize, usize, i64)) {
        self.nodes[self.len] = node;
        self.len += 1;
    }

    #[inline]
    fn pop(&mut self) -> Option<(usize, usize, i64)> {
        self.len = self.len.checked_sub(1)?;
        Some(self.nodes[self.len])
    }
}

/// Interleaved upper 21 bits of each coordinate (steps of 2 cm).
fn morton(center: [i32; 3]) -> u64 {
    let spread = |v: i32| {
        let mut v = u64::from((v as u32 ^ 0x8000_0000) >> 11);
        v = (v | v << 32) & 0x001F_0000_0000_FFFF;
        v = (v | v << 16) & 0x001F_0000_FF00_00FF;
        v = (v | v << 8) & 0x100F_00F0_0F00_F00F;
        v = (v | v << 4) & 0x10C3_0C30_C30C_30C3;
        (v | v << 2) & 0x1249_2492_4924_9249
    };
    spread(center[0]) | spread(center[1]) << 1 | spread(center[2]) << 2
}
