//! Exact solve of all links of a group at once.
//!
//! Every link asks for one number: how hard it pulls. The pulls depend on
//! each other only where links share a body, so with the links listed along
//! the chain the equations form a narrow band, and a chain of `n` links
//! costs about `n` steps. All arithmetic is `f64` `+ - * /` in an order
//! given by the links' keys: the same bits on every server.

use super::link_groups::Joined;

pub(crate) type Vec3 = [f64; 3];

/// Share of a link's own term below which what is left of it is rounding:
/// the link adds nothing to the others (the last link of a closed ring of
/// rods, say) and is skipped.
const NOTHING_LEFT: f64 = 1e-9;

/// Which links of a group share a body: the shape of the equations, fixed
/// for a tick.
pub(crate) struct LinkMatrix {
    /// Row `l` holds the columns `first[l]..=l`, starting at `row_start[l]`.
    first: Vec<usize>,
    row_start: Vec<usize>,
    /// (link, earlier or same link, shared member, sign).
    shared: Vec<(usize, usize, usize, f64)>,
}

impl LinkMatrix {
    pub fn new(links: &[Joined], movable: &[bool]) -> Self {
        let mut at: Vec<Vec<(usize, f64)>> = vec![Vec::new(); movable.len()];
        let mut first: Vec<usize> = (0..links.len()).collect();
        let mut shared = Vec::new();
        for (l, link) in links.iter().enumerate() {
            for (member, sign) in [(link.a, 1.0), (link.b, -1.0)] {
                if !movable[member] {
                    continue;
                }
                at[member].push((l, sign));
                for &(m, other) in &at[member] {
                    first[l] = first[l].min(m);
                    shared.push((l, m, member, sign * other));
                }
            }
        }
        let mut row_start = vec![0];
        for (l, f) in first.iter().enumerate() {
            row_start.push(row_start[l] + l - f + 1);
        }
        Self { first, row_start, shared }
    }

    /// How hard every link must pull (in mass times units) to bring its ends
    /// together by its `errors` along its `normals` (from `b` to `a`), if
    /// the members move as easily as `weight` says.
    pub fn pulls(&self, normals: &[Vec3], errors: &[f64], weight: &[f64]) -> Vec<f64> {
        let n = errors.len();
        let at = |row: usize, col: usize| self.row_start[row] + col - self.first[row];
        let mut a = vec![0.0f64; self.row_start[n]];
        for &(l, m, member, sign) in &self.shared {
            let (p, q) = (normals[l], normals[m]);
            a[at(l, m)] += sign * weight[member] * (p[0] * q[0] + p[1] * q[1] + p[2] * q[2]);
        }
        // Factor into L·D·Lᵀ in place: D on the diagonal, L left of it.
        let mut used = vec![true; n];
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
        let mut pull = errors.to_vec();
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
        pull
    }

    /// How far each member moves so that every link's ends come together by
    /// its `errors` along its `normals` (from `b` to `a`). `weight`: how
    /// easily each member moves.
    pub fn solve(&self, links: &[Joined], normals: &[Vec3], errors: &[f64], weight: &[f64]) -> Vec<Vec3> {
        let pulls = self.pulls(normals, errors, weight);
        let mut moved = vec![[0.0; 3]; weight.len()];
        for ((link, normal), pull) in links.iter().zip(normals).zip(pulls) {
            for (member, sign) in [(link.a, -1.0), (link.b, 1.0)] {
                for k in 0..3 {
                    moved[member][k] += sign * pull * weight[member] * normal[k];
                }
            }
        }
        moved
    }
}
