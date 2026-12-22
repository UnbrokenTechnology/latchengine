use glam::DVec3 as V;
use latch_core::{
    ecs::Component,
    level::{
        geometry::{Bounds, Solid},
        index::Index,
    },
    scheduler::Simulation,
    units::UNITS_PER_METRE,
    LevelBox,
};

const SCALE: f64 = UNITS_PER_METRE as f64;
const EPS: f64 = 0.00005;

/// An envelope through the leading edges. Distances are horizontal metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    pub uphill: V,
    pub rise: f64,
    pub depth: f64,
    start: V,
    length: f64,
    approach: f64,
    left: f64,
    right: f64,
}

impl Flight {
    /// Convolve the clamped line with a box one tread wide. This rounds
    /// both corners and leaves the grade and the flats exactly straight.
    pub fn height(&self, point: V) -> f64 {
        let x = (point - self.start).dot(self.uphill);
        let h = self.depth * 0.5;
        let corner = |d: f64| {
            if d < -h {
                0.
            } else if d > h {
                d
            } else {
                (d + h).powi(2) / (4. * h)
            }
        };
        self.start.y + (corner(x) - corner(x - self.length)) * self.rise / self.depth
    }

    // Snap a walking target to a tread centre. Constrain its index by
    // the other foot so rounding the beat to a tick cannot skip a step.
    pub(super) fn next_tread(self, p: V, stance: V, direction: V) -> V {
        let s = (p - self.start).dot(self.uphill) / self.depth;
        let prev = ((stance - self.start).dot(self.uphill) / self.depth).floor();
        let n = (self.length / self.depth).round();
        let index = if direction.dot(self.uphill) > 0. {
            if prev >= 1. && prev < n {
                prev + 1.
            } else {
                s.floor().min(prev.max(0.) + 1.)
            }
        } else if prev > 1. && prev <= n {
            prev - 1.
        } else {
            s.floor().max(prev.min(n + 1.) - 1.)
        };
        if index < 1. || index > n {
            p
        } else {
            p + self.uphill * ((index + 0.5 - s) * self.depth)
        }
    }

    fn contains(&self, p: V) -> bool {
        let x = (p - self.start).dot(self.uphill);
        let z = p.dot(self.uphill.cross(V::Y));
        x >= -self.approach
            && x <= self.length + self.depth
            && z >= self.left
            && z <= self.right
            && (self.height(p) - p.y).abs() <= self.rise + 0.08
    }
}

#[derive(Clone, Copy)]
struct Face {
    bottom: f64,
    centre: V,
    normal: V,
    u: V,
    v: V,
    width: f64,
    depth: f64,
}

impl Face {
    fn top(s: &Solid) -> Self {
        let (p, axes, half) = s.frame();
        let i = (0..3)
            .max_by(|&a, &b| axes.col(a).y.abs().total_cmp(&axes.col(b).y.abs()))
            .unwrap();
        let normal = axes.col(i) * axes.col(i).y.signum();
        let (u, v) = ((i + 1) % 3, (i + 2) % 3);
        Self {
            bottom: s.bounds().corners().0.y / SCALE,
            centre: (p + normal * half[i]) / SCALE,
            normal,
            u: axes.col(u),
            v: axes.col(v),
            width: half[u] / SCALE,
            depth: half[v] / SCALE,
        }
    }

    fn height(self, mut p: V) -> Option<f64> {
        if self.normal.y < 0.707 {
            return None;
        }
        p.y += self.normal.dot(self.centre - p) / self.normal.y;
        let r = p - self.centre;
        (r.dot(self.u).abs() <= self.width + EPS && r.dot(self.v).abs() <= self.depth + EPS)
            .then_some(p.y)
    }

    fn span(self, axis: V) -> f64 {
        self.width * self.u.dot(axis).abs() + self.depth * self.v.dot(axis).abs()
    }
    fn flat(self) -> bool {
        self.normal.y > 1. - 1e-10
    }
}

use glam::IVec3;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

// Include one neighbouring cell on each side: even at maximum tread depth
// the approach, three adjacent steps and the rounded ends fit in the halo.
const CELL: f64 = 4.;
const MAX_CELLS_PER_BOX: i64 = 512;
fn cell(point: V) -> IVec3 {
    (point / CELL).floor().as_ivec3()
}

fn cells(low: IVec3, high: IVec3) -> impl Iterator<Item = IVec3> {
    (low.x..=high.x).flat_map(move |x| {
        (low.y..=high.y).flat_map(move |y| (low.z..=high.z).map(move |z| IVec3::new(x, y, z)))
    })
}

/// Spatially cached analysis of the solid level. Long floors are kept once
/// instead of allocating a grid proportional to the volume of the room.
#[derive(Default)]
pub struct Terrain {
    revisions: Vec<Arc<()>>,
    boxes: Vec<LevelBox>,
    buckets: HashMap<IVec3, Vec<usize>>,
    large: Vec<usize>,
    patches: RwLock<HashMap<IVec3, Patch>>,
}

impl Terrain {
    pub fn new(boxes: impl IntoIterator<Item = LevelBox>) -> Self {
        let mut terrain = Self::default();
        terrain.update(boxes);
        terrain
    }

    fn index_box(&mut self, index: usize, shape: LevelBox, insert: bool) {
        let (low, high) = Solid::new(index as u64, shape).bounds().corners();
        let low = cell(low / SCALE - V::splat(EPS));
        let high = cell(high / SCALE + V::splat(EPS));
        let update = |entries: &mut Vec<usize>| {
            if insert {
                entries.push(index)
            } else {
                entries.retain(|&entry| entry != index)
            }
        };
        let extent = (high - low + IVec3::ONE).as_i64vec3();
        if extent.x * extent.y * extent.z > MAX_CELLS_PER_BOX {
            update(&mut self.large);
        } else {
            for key in cells(low, high) {
                let entries = self.buckets.entry(key).or_default();
                update(entries);
                if entries.is_empty() {
                    self.buckets.remove(&key);
                }
            }
        }
        let patches = self.patches.get_mut().unwrap();
        if !patches.is_empty() {
            patches.retain(|key, _| {
                !key.cmpge(low - IVec3::ONE).all() || !key.cmple(high + IVec3::ONE).all()
            });
        }
    }

    fn update(&mut self, boxes: impl IntoIterator<Item = LevelBox>) {
        let mut length = 0;
        for (index, shape) in boxes.into_iter().enumerate() {
            length = index + 1;
            if let Some(&old) = self.boxes.get(index) {
                if old == shape {
                    continue;
                }
                self.index_box(index, old, false);
                self.boxes[index] = shape;
            } else {
                self.boxes.push(shape);
            }
            self.index_box(index, shape, true);
        }
        while self.boxes.len() > length {
            let old = self.boxes.pop().unwrap();
            self.index_box(self.boxes.len(), old, false);
        }
    }

    pub(crate) fn refresh(&mut self, state: &Simulation) {
        let world = state.world();
        let ids = world.archetypes_with(LevelBox::id());
        let columns = ids
            .iter()
            .map(|&id| world.storage(id).unwrap().column(LevelBox::id()).unwrap());
        if ids.len() == self.revisions.len()
            && columns
                .clone()
                .zip(&self.revisions)
                .all(|(column, previous)| Arc::ptr_eq(column.revision(), previous))
        {
            return;
        }
        self.revisions.clear();
        self.revisions
            .extend(columns.clone().map(|column| column.revision().clone()));
        let pages: Vec<_> = columns
            .map(|column| column.pages_read_typed::<LevelBox>().unwrap())
            .collect();
        self.update(
            pages
                .iter()
                .flat_map(|column| column.pages().iter().flat_map(|page| page.iter().copied())),
        );
    }

    fn query<T>(&self, point: V, read: impl FnOnce(&Patch) -> T) -> T {
        let key = cell(point);
        if let Some(patch) = self.patches.read().unwrap().get(&key) {
            return read(patch);
        }
        let mut patches = self.patches.write().unwrap();
        let patch = patches.entry(key).or_insert_with(|| {
            let mut indices = Vec::new();
            for neighbour in cells(key - IVec3::ONE, key + IVec3::ONE) {
                if let Some(entries) = self.buckets.get(&neighbour) {
                    indices.extend_from_slice(entries);
                }
            }
            for &index in &self.large {
                let (low, high) = Solid::new(index as u64, self.boxes[index]).bounds().corners();
                if cell(low / SCALE - V::splat(EPS))
                    .cmple(key + IVec3::ONE)
                    .all()
                    && cell(high / SCALE + V::splat(EPS))
                        .cmpge(key - IVec3::ONE)
                        .all()
                {
                    indices.push(index);
                }
            }
            indices.sort_unstable();
            indices.dedup();
            Patch::new(indices.into_iter().map(|index| self.boxes[index]))
        });
        read(patch)
    }

    pub fn flight(&self, bottom: V) -> Option<Flight> {
        self.query(bottom, |patch| patch.flight(bottom))
    }
    pub fn floor(&self, point: V, above: f64, below: f64) -> Option<f64> {
        self.surface(point, above, below).map(|surface| surface.0)
    }
    pub(super) fn surface(&self, point: V, above: f64, below: f64) -> Option<(f64, V)> {
        if above.max(below) > CELL {
            // Public callers may request probes longer than the gait halo.
            return self
                .boxes
                .iter()
                .enumerate()
                .filter_map(|(index, &shape)| {
                    let face = Face::top(&Solid::new(index as u64, shape));
                    let height = face.height(point)?;
                    (height >= point.y - below - EPS && height <= point.y + above + EPS)
                        .then_some((height, face.normal))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
        }
        self.query(point, |patch| patch.surface(point, above, below))
    }
}

struct Patch {
    index: Index,
    faces: Vec<Face>,
    flights: Vec<Flight>,
}
impl Patch {
    pub fn new(boxes: impl IntoIterator<Item = LevelBox>) -> Self {
        let boxes: Vec<_> = boxes.into_iter().collect();
        let solids: Vec<_> = boxes
            .iter()
            .enumerate()
            .map(|(i, &b)| Solid::new(i as u64, b))
            .collect();
        let faces = solids.iter().map(Face::top).collect();
        let mut result = Self {
            index: Index::new(solids),
            faces,

            flights: vec![],
        };
        result.find_flights();
        result
    }

    pub(super) fn surface(&self, p: V, above: f64, below: f64) -> Option<(f64, V)> {
        let mut best: Option<(f64, V)> = None;
        let lo = p.y - below - EPS;
        let hi = p.y + above + EPS;
        self.index.visit(
            Bounds::from_units(
                (p - V::Y * below - V::splat(EPS)) * SCALE,
                (p + V::Y * above + V::splat(EPS)) * SCALE,
            ),
            |s| {
                if let Some(y) = self.faces[s.id() as usize].height(p) {
                    if y >= lo && y <= hi && best.is_none_or(|(h, _)| y > h) {
                        best = Some((y, self.faces[s.id() as usize].normal));
                    }
                }
            },
        );
        best
    }

    pub fn flight(&self, bottom: V) -> Option<Flight> {
        let mut matches = self.flights.iter().filter(|f| f.contains(bottom));
        let flight = *matches.next()?;
        matches.next().is_none().then_some(flight)
    }

    // Start with a real footprint and extend in each horizontal direction.
    // Adjacency is tested along the face axes, never on world AABBs.
    fn find_flights(&mut self) {
        let mut sorted = self.faces.clone();
        sorted.sort_by(|a, b| a.centre.y.total_cmp(&b.centre.y));
        for &base in &sorted {
            if !base.flat() {
                continue;
            }
            for a in [base.u, -base.u, base.v, -base.v] {
                let depth = 2. * base.span(a);
                if !(0.12..=0.8).contains(&depth) {
                    continue;
                }
                let side = a.cross(V::Y);
                let first = base.centre - a * (depth * 0.5);
                if self.flights.iter().any(|f| {
                    f.uphill.dot(a) > 0.99999
                        && f.contains(first)
                        && (f.height(first) - first.y).abs() < 0.002
                }) {
                    continue;
                }
                let mut left = first.dot(side) - base.span(side);
                let mut right = first.dot(side) + base.span(side);
                let mut rise = 0.;
                let mut count = 1;
                loop {
                    let edge = first + a * (count as f64 * depth);
                    let y = first.y + (count - 1) as f64 * rise;
                    let lo = sorted.partition_point(|f| f.centre.y < y + 0.034);
                    let hi = sorted.partition_point(|f| f.centre.y <= y + 0.302);
                    let mut candidates = sorted[lo..hi].iter().filter(|f| {
                        let dy = f.centre.y - y;
                        f.flat()
                            && (0.035..=0.301).contains(&dy)
                            && (count == 1 || (dy - rise).abs() < 0.002)
                            && f.u.dot(a).abs().max(f.v.dot(a).abs()) > 1. - 1e-9
                            && ((f.centre - edge).dot(a) - f.span(a)).abs() < EPS
                            && f.span(a) * 2. >= depth - EPS
                            && right.min(f.centre.dot(side) + f.span(side))
                                - left.max(f.centre.dot(side) - f.span(side))
                                >= 0.25
                    });
                    let Some(next) = candidates.next() else {
                        break;
                    };
                    if candidates.next().is_some() {
                        break;
                    }
                    if count == 1 {
                        rise = next.centre.y - y;
                    }
                    left = left.max(next.centre.dot(side) - next.span(side));
                    right = right.min(next.centre.dot(side) + next.span(side));
                    count += 1;
                    if (2. * next.span(a) - depth).abs() > EPS {
                        break;
                    }
                }
                if count < 3 {
                    continue;
                }
                let start = first - a * depth - V::Y * rise;
                let length = count as f64 * depth;
                // Require a real approach and reject obstructions inside the strip.
                // The whole approach interval must be supported, not
                // merely a point at the centre of a narrower patch.
                let approach = self.faces.iter().find(|f| {
                    f.flat()
                        && (f.centre.y - start.y).abs() < 0.002
                        && (f.centre - start).dot(a) - f.span(a) <= EPS
                        && (f.centre - start).dot(a) + f.span(a) >= depth - EPS
                        && f.u.dot(a).abs().max(f.v.dot(a).abs()) > 1. - 1e-9
                        && right.min(f.centre.dot(side) + f.span(side))
                            - left.max(f.centre.dot(side) - f.span(side))
                            >= 0.25
                });
                let Some(approach) = approach else {
                    continue;
                };
                left = left.max(approach.centre.dot(side) - approach.span(side));
                right = right.min(approach.centre.dot(side) + approach.span(side));
                let blocked = self.faces.iter().any(|f| {
                    let x = (f.centre - start).dot(a);
                    let z = f.centre.dot(side);
                    let near = x - f.span(a);
                    let far = x + f.span(a);
                    if far <= EPS
                        || near >= length + depth - EPS
                        || z + f.span(side) <= left + EPS
                        || z - f.span(side) >= right - EPS
                    {
                        return false;
                    }
                    let expected = start.y + rise * ((near + EPS) / depth).floor().max(0.);
                    f.centre.y > expected + 0.003 && f.bottom < expected + 1.8
                });
                if !blocked {
                    self.flights.push(Flight {
                        uphill: a,
                        rise,
                        depth,
                        start,
                        length,
                        approach: (approach.span(a) - (approach.centre - start).dot(a))
                            .clamp(0., depth),
                        left,
                        right,
                    });
                }
            }
        }
    }
}
