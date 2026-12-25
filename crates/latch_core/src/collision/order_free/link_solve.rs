//! Exact solve of all links of a group at once.
//!
//! Every link asks for one number: how hard it pulls. The pulls depend on
//! each other only where links share a body, so with the links listed along
//! the chain the equations form a narrow band, and a chain of `n` links
//! costs about `n` steps. All arithmetic is `f64` `+ - * /` in an order
//! given by the links' keys: the same bits on every server.

use super::link_groups::Joined;
use super::memory::filled;

pub(crate) type Vec3 = [f64; 3];

/// Share of a link's own term below which what is left of it is rounding:
/// the link adds nothing to the others (the last link of a closed ring of
/// rods, say) and is skipped.
const NOTHING_LEFT: f64 = 1e-9;

/// Which links of a group share a body: the shape of the equations, fixed
/// for a tick.
#[derive(Default)]
pub(crate) struct LinkMatrix {
    /// Row `l` holds the columns `first[l]..=l`, starting at `row_start[l]`.
    first: Vec<usize>,
    row_start: Vec<usize>,
    /// (link, earlier or same link, shared member, sign).
    shared: Vec<(usize, usize, usize, f64)>,
}

/// What finding the shape works in: for every member the links at it, in
/// the order they were added, as a list through `nodes`.
#[derive(Default)]
pub(crate) struct ShapeWork {
    /// (first, last) node of every member, `NONE` if it has none.
    at: Vec<(u32, u32)>,
    /// (link, sign, next node).
    nodes: Vec<(usize, f64, u32)>,
}

const NONE: u32 = u32::MAX;

/// What solving the equations works in.
#[derive(Default)]
pub(crate) struct MatrixWork {
    entries: Vec<f64>,
    used: Vec<bool>,
    /// How hard every link pulls: the answer of `LinkMatrix::pulls`.
    pub pull: Vec<f64>,
}

impl LinkMatrix {
    /// Become the shape of these links.
    pub fn set(&mut self, links: &[Joined], movable: &[bool], work: &mut ShapeWork) {
        let ShapeWork { at, nodes } = work;
        filled(at, movable.len(), (NONE, NONE));
        nodes.clear();
        let Self { first, row_start, shared } = self;
        first.clear();
        first.extend(0..links.len());
        shared.clear();
        for (l, link) in links.iter().enumerate() {
            for (member, sign) in [(link.a, 1.0), (link.b, -1.0)] {
                if !movable[member] {
                    continue;
                }
                let node = nodes.len() as u32;
                nodes.push((l, sign, NONE));
                match &mut at[member] {
                    list @ (NONE, _) => *list = (node, node),
                    (_, last) => {
                        nodes[*last as usize].2 = node;
                        *last = node;
                    }
                }
                let mut next = at[member].0;
                while next != NONE {
                    let (m, other, after) = nodes[next as usize];
                    first[l] = first[l].min(m);
                    shared.push((l, m, member, sign * other));
                    next = after;
                }
            }
        }
        row_start.clear();
        row_start.push(0);
        for (l, f) in first.iter().enumerate() {
            row_start.push(row_start[l] + l - f + 1);
        }
    }

    /// How hard every link must pull (in mass times units) to bring its ends
    /// together by its `errors` along its `normals` (from `b` to `a`), if
    /// the members move as easily as `weight` says. Leaves it in `work.pull`.
    pub fn pulls(&self, normals: &[Vec3], errors: &[f64], weight: &[f64], work: &mut MatrixWork) {
        let n = errors.len();
        let at = |row: usize, col: usize| self.row_start[row] + col - self.first[row];
        let MatrixWork { entries, used, pull } = work;
        let a = filled(entries, self.row_start[n], 0.0);
        for &(l, m, member, sign) in &self.shared {
            let (p, q) = (normals[l], normals[m]);
            a[at(l, m)] += sign * weight[member] * (p[0] * q[0] + p[1] * q[1] + p[2] * q[2]);
        }
        // Factor into L·D·Lᵀ in place: D on the diagonal, L left of it.
        let used = filled(used, n, true);
        for row in 0..n {
            let own = a[at(row, row)];
            for col in self.first[row]..row {
                let mut v = a[at(row, col)];
                for k in self.first[row].max(self.first[col])..col {
                    v -= a[at(row, k)] * a[at(col, k)];
                }
                a[at(row, col)] = v;
            }
            let mut left = own;
            for col in self.first[row]..row {
                let v = a[at(row, col)];
                let scaled = if used[col] { v / a[at(col, col)] } else { 0.0 };
                left -= v * scaled;
                a[at(row, col)] = scaled;
            }
            used[row] = left > own * NOTHING_LEFT;
            a[at(row, row)] = left;
        }
        pull.clear();
        pull.extend_from_slice(errors);
        for row in 0..n {
            for col in self.first[row]..row {
                pull[row] -= a[at(row, col)] * pull[col];
            }
        }
        for row in 0..n {
            pull[row] = if used[row] { pull[row] / a[at(row, row)] } else { 0.0 };
        }
        for row in (0..n).rev() {
            for col in self.first[row]..row {
                pull[col] -= a[at(row, col)] * pull[row];
            }
        }
    }

    /// How far each member moves so that every link's ends come together by
    /// its `errors` along its `normals` (from `b` to `a`). `weight`: how
    /// easily each member moves. Leaves it in `moved`.
    pub fn solve(&self, links: &[Joined], normals: &[Vec3], errors: &[f64], weight: &[f64], work: &mut MatrixWork, moved: &mut Vec<Vec3>) {
        self.pulls(normals, errors, weight, work);
        let moved = filled(moved, weight.len(), [0.0; 3]);
        for ((link, normal), pull) in links.iter().zip(normals).zip(&work.pull) {
            for (member, sign) in [(link.a, -1.0), (link.b, 1.0)] {
                for k in 0..3 {
                    moved[member][k] += sign * pull * weight[member] * normal[k];
                }
            }
        }
    }
}
