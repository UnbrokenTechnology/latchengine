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
#[derive(Clone, Copy, Debug)]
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
            bottom: s.bounds().lo.y / SCALE,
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

/// Shared immutable level analysis. Rebuild when the solid level changes.
#[derive(Default)]
pub struct Terrain {
    index: Index,
    faces: Vec<Face>,
    flights: Vec<Flight>,
    boxes: Vec<LevelBox>,
}

impl Terrain {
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
            boxes,
            flights: vec![],
        };
        result.find_flights();
        result
    }

    pub(crate) fn refresh(&mut self, state: &Simulation, scratch: &mut Vec<LevelBox>) -> bool {
        scratch.clear();
        let world = state.world();
        for &id in world.archetypes_with(LevelBox::id()) {
            let column = world.storage(id).unwrap().column(LevelBox::id()).unwrap();
            let boxes = column.pages_read_typed::<LevelBox>().unwrap();
            for page in boxes.pages() {
                scratch.extend_from_slice(page);
            }
        }
        if *scratch == self.boxes {
            return false;
        }
        *self = Self::new(scratch.iter().copied());
        true
    }

    /// Nearest walkable patch below the upper limit of this vertical probe.
    pub fn floor(&self, p: V, above: f64, below: f64) -> Option<f64> {
        self.surface(p, above, below).map(|s| s.0)
    }

    pub(super) fn surface(&self, p: V, above: f64, below: f64) -> Option<(f64, V)> {
        let mut best: Option<(f64, V)> = None;
        let lo = p.y - below - EPS;
        let hi = p.y + above + EPS;
        self.index.visit(
            Bounds {
                lo: (p - V::Y * below - V::splat(EPS)) * SCALE,
                hi: (p + V::Y * above + V::splat(EPS)) * SCALE,
            },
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
