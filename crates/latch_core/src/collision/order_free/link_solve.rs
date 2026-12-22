//! Exact solve of all links of a group at once.
//!
//! Every link asks for one number: how hard it pulls. The pulls depend on
//! each other only where links share a body, so with the links listed along
//! the chain the equations form a narrow band, and a chain of `n` links
//! costs about `n` steps. All arithmetic is on whole numbers: the same bits on
//! every server.

use crate::fine::{product, quotient, Fine3, FINE_BITS};
use super::link_groups::Joined;
use crate::fixed::{dot, round_shift_wide, Fixed3, UNIT_BITS};

/// Fractional bits of how easily a body moves (one over its mass, counted in
/// that of the group's lightest body) and of the matrix.
pub(super) const EASE_BITS: u32 = 56;

/// Fractional bits of the factors left of the matrix's diagonal. A net pulled
/// nearly flat has nearly no answer, and factors and pulls of any size:
/// [`product`] keeps those in range.
const FACTOR_BITS: u32 = 48;

/// The most one link moves a body in one solve: 2^24 units (168 m), with
/// [`UNIT_BITS`] more bits. It bounds the places a system with nearly no
/// answer gives.
const FARTHEST: i128 = 1 << (24 + FINE_BITS + UNIT_BITS);

/// Share of a link's own term, 1/2^30, below which what is left of it is rounding:
/// the link adds nothing to the others (the last link of a closed ring of
/// rods, say) and is skipped.
const NOTHING_LEFT_BITS: u32 = 30;

/// Which links of a group share a body: the shape of the equations, fixed
/// for a tick.
pub(crate) struct LinkMatrix {
    /// Row `l` holds the columns `first[l]..=l`, starting at `row_start[l]`.
    first: Vec<usize>,
    row_start: Vec<usize>,
    /// (link, earlier or same link, shared member, sign).
    shared: Vec<(usize, usize, usize, i64)>,
}

impl LinkMatrix {
    pub fn new(links: &[Joined], movable: &[bool]) -> Self {
        let mut at: Vec<Vec<(usize, i64)>> = vec![Vec::new(); movable.len()];
        let mut first: Vec<usize> = (0..links.len()).collect();
        let mut shared = Vec::new();
        for (l, link) in links.iter().enumerate() {
            for (member, sign) in [(link.a, 1), (link.b, -1)] {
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

    /// How hard every link must pull (in masses of the lightest body times
    /// 2^24ths of a unit) to bring its ends
    /// together by its `errors` along its `normals` (from `b` to `a`), if
    /// the members move as easily as `weight` says.
    pub fn pulls(&self, normals: &[Fixed3], errors: &[i64], weight: &[i64]) -> Vec<i128> {
        let n = errors.len();
        let at = |row: usize, col: usize| self.row_start[row] + col - self.first[row];
        let mut a = vec![0i128; self.row_start[n]];
        for &(l, m, member, sign) in &self.shared {
            let alike = sign * dot(normals[l], normals[m]);
            a[at(l, m)] += (i128::from(weight[member]) * i128::from(alike)) >> (2 * UNIT_BITS);
        }
        // Factor into L·D·Lᵀ in place: D on the diagonal, L left of it.
        let mut used = vec![true; n];
        for row in 0..n {
            let own = a[at(row, row)];
            for col in self.first[row]..row {
                let mut v = a[at(row, col)];
                for k in self.first[row].max(self.first[col])..col {
                    v = v.saturating_sub(product(a[at(row, k)], a[at(col, k)], FACTOR_BITS));
                }
                a[at(row, col)] = v;
            }
            let mut left = own;
            for col in self.first[row]..row {
                let v = a[at(row, col)];
                let scaled = if used[col] { quotient(v, a[at(col, col)], FACTOR_BITS) } else { 0 };
                left = left.saturating_sub(product(v, scaled, FACTOR_BITS));
                a[at(row, col)] = scaled;
            }
            used[row] = left > own >> NOTHING_LEFT_BITS;
            a[at(row, row)] = left;
        }
        let mut pull: Vec<i128> = errors.iter().copied().map(i128::from).collect();
        for row in 0..n {
            for col in self.first[row]..row {
                pull[row] = pull[row].saturating_sub(product(a[at(row, col)], pull[col], FACTOR_BITS));
            }
        }
        for row in 0..n {
            pull[row] = if used[row] { quotient(pull[row], a[at(row, row)], EASE_BITS) } else { 0 };
        }
        for row in (0..n).rev() {
            for col in self.first[row]..row {
                pull[col] = pull[col].saturating_sub(product(a[at(row, col)], pull[row], FACTOR_BITS));
            }
        }
        pull
    }

    /// How far each member moves so that every link's ends come together by
    /// its `errors` along its `normals` (from `b` to `a`). `weight`: how
    /// easily each member moves.
    pub fn solve(&self, links: &[Joined], normals: &[Fixed3], errors: &[i64], weight: &[i64]) -> Vec<Fine3> {
        let pulls = self.pulls(normals, errors, weight);
        let mut moved = vec![[0; 3]; weight.len()];
        for ((link, normal), pull) in links.iter().zip(normals).zip(pulls) {
            for (member, sign) in [(link.a, -1), (link.b, 1)] {
                // With the 30 bits of a unit vector left over.
                let far = product(pull, i128::from(sign * weight[member]), EASE_BITS - UNIT_BITS).clamp(-FARTHEST, FARTHEST);
                for k in 0..3 {
                    moved[member][k] += round_shift_wide(far * i128::from(normal[k]), 2 * UNIT_BITS);
                }
            }
        }
        moved
    }
}
