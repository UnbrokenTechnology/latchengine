//! A light body among heavier ones: their pushes on its momentum, at once.
//!
//! Solved one contact at a time, a light body passes on next to nothing of a
//! heavy one's push: a push changes both by the same momentum, and the light
//! one cannot carry more than its own mass times its speed. Pressed between
//! two bodies 1,000 times as heavy, it would need thousands of passes to make
//! the second one feel the first. So the light body looks for the one motion
//! at which all pushes on it balance, with each heavier neighbour giving way
//! as much as its mass asks for, and leaves each of them its push. They take
//! it in the next pass, so influence still travels one relation per pass.
//!
//! What the light body gains and what the heavier ones lose is the same
//! momentum to the last digit (but for rounding to 1/256 unit), except where
//! the ground takes it, as in `PairState::momentum`.

use super::body::Body;
use crate::fine::{along, fine, quotient, to_fixed, wide_dot, Fine3, FINE_BITS};
use super::pair_push::{PairState, PUSH_BITS};
use super::solver::PassState;
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::fixed::{add, round_shift_wide, sub, Fixed3, FARTHEST_PUSH, LENGTH_BITS, UNIT, UNIT_BITS};

/// From this mass ratio on the lighter body of a pair works out the push.
/// Nearer to 1, solving the pair alone does well.
const MUCH_HEAVIER: i64 = 2;

/// A light body finds contacts it runs into only because others push it in
/// up to this many rounds; the next pass finds the rest.
const CONTACT_ROUNDS: usize = 4;

/// [`FARTHEST_PUSH`] as a `fine` length.
const FARTHEST: i64 = FARTHEST_PUSH << (FINE_BITS - LENGTH_BITS);

pub(crate) fn is_light_for(light: &Body, heavy: &Body) -> bool {
    is_light(light.mass, heavy.mass)
}

/// The same for two masses.
pub(crate) fn is_light(light: i64, heavy: i64) -> bool {
    heavy >= light * MUCH_HEAVIER
}

/// The push of a light body on a heavier one's momentum.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Press {
    /// From the heavier body to the light one.
    normal: Fixed3,
    /// How far the push moves the heavier body, against `normal` (see `fine`).
    far: i64,
    /// The same as a displacement.
    pub push: Fixed3,
    /// How `push` differs from the one a pass earlier, which is the one the
    /// heavier body has taken so far.
    change: Fixed3,
}

impl Press {
    /// What a tick could never leave behind: read by mistake, it shows.
    #[cfg(test)]
    pub const GARBAGE: Self = Self { normal: [9_999; 3], far: 123_456_789, push: [-55_555; 3], change: [77_777; 3] };

    pub fn pushes(&self) -> bool {
        self.far > 0
    }

    fn followed_by(&self, normal: Fixed3, far: i64) -> Self {
        let bits = UNIT_BITS + FINE_BITS - LENGTH_BITS;
        let push = normal.map(|n| round_shift_wide(i128::from(n) * -i128::from(far), bits));
        Self { normal, far, push, change: sub(push, self.push) }
    }
}

/// A heavier neighbour as the previous pass left it.
pub(crate) struct Heavier<'a> {
    /// Where the light body's list has this relation.
    pub entry: usize,
    pub state: &'a PassState,
    pub pair: PairState,
}

/// The light body's side of it.
pub(crate) struct Light<'a> {
    pub body: &'a Body,
    /// As the previous pass left it.
    pub state: &'a PassState,
    /// Its momentum if none of the heavier ones pushed, as a displacement.
    pub free: Fixed3,
    /// What it left for its neighbours in the previous pass, by entry.
    pub pressed: &'a [Press],
}

/// Temporary storage reused across bodies in one parallel task.
#[derive(Default)]
pub(super) struct Contacts {
    planes: Vec<Plane>,
    walls: Vec<Plane>,
    pushing: Vec<Option<usize>>,
    search: Search,
}

/// What `balance` knows of each plane while it looks; kept only to spare
/// the allocations.
#[derive(Default)]
pub(crate) struct Search {
    /// How much is missing where the search stands.
    missing: Vec<i64>,
    /// The same at the end of the step being tried.
    missing_ahead: Vec<i64>,
    /// How far the step goes along each plane's normal.
    toward: Vec<i64>,
}

impl Light<'_> {
    /// Solve the contacts with all `heavier` neighbours. Returns what their
    /// pushes add to the light body's momentum, and leaves them theirs in
    /// `press` (by entry).
    pub(super) fn press(&self, heavier: &[Heavier], press: &mut [Press], model: &ContactModel, contacts: &mut Contacts) -> Fixed3 {
        let free = fine(self.free);
        let mut x = fine(self.state.off);
        let Contacts { planes, walls, pushing, search } = contacts;
        planes.clear();
        walls.clear();
        self.walls(walls);
        // For each heavier one, the plane that pushes it too.
        pushing.clear();
        pushing.resize(heavier.len(), None);
        for round in 0..CONTACT_ROUNDS {
            let known = planes.len();
            for (h, at) in heavier.iter().zip(pushing.iter_mut()).filter(|(_, at)| at.is_none()) {
                *at = self.add_contact(h, x, model, planes);
            }
            // Walls count only once the body would leave through them.
            walls.retain(|wall| {
                let met = wall.missing(x) > 0;
                if met {
                    planes.push(*wall);
                }
                !met
            });
            if round > 0 && planes.len() == known {
                break;
            }
            x = balance(free, x, planes, search).map(|c| c.clamp(-FARTHEST, FARTHEST));
        }
        for (h, at) in heavier.iter().zip(pushing.iter().copied()) {
            let (normal, far) = match at {
                Some(p) if !h.pair.other.fixed => (planes[p].normal, (planes[p].missing(x) << PUSH_BITS) / h.pair.other.off_pushes),
                _ => ([0; 3], 0),
            };
            press[h.entry] = self.pressed[h.entry].followed_by(normal, far);
        }
        to_fixed(sub(x, free))
    }

    /// If the light body, moving by `x`, touches `h`, add what that asks of
    /// it to `planes`. Returns the index of the plane whose push `h` takes.
    fn add_contact(&self, h: &Heavier, x: Fine3, model: &ContactModel, planes: &mut Vec<Plane>) -> Option<usize> {
        let (pair, old) = (&h.pair, &self.pressed[h.entry]);
        // The heavier one has not taken the last change yet, but will.
        let its_off = add(h.state.off, old.change);
        let theirs = fine(its_off);
        let motion = to_fixed(sub(x, theirs));
        let normal = match first_touch(pair.start, motion, pair.reach) {
            Some((_, at)) => pair.unit(at),
            // They do not meet any more because this push keeps them apart.
            None if old.pushes() => old.normal,
            None => return None,
        };
        // Standing still, the other leaves this room along the normal.
        // A push that one of the two holds for the other (`PairState::held`)
        // counts as received where that asks less of this body, and never
        // where it would ask more: a record only makes a push smaller.
        let room = (pair.target() << (FINE_BITS - LENGTH_BITS)) - along(normal, fine(pair.start));
        let bound = room + along(normal, theirs) + along(normal, fine(pair.held)).min(0);
        let index = planes.len();
        if pair.other.fixed {
            planes.push(Plane { normal, bound, stiff: RIGID });
            return Some(index);
        }
        // `n` contacts push the heavier one; each is given a part of its mass.
        let n = pair.other.off_pushes;
        let ratio = |height: i64| stiffness(pair.other.mass, pair.me.mass, height);
        let split = |stiff: i64| ((stiff << PUSH_BITS) / n).min(RIGID);
        // The push it has already taken is open to change too.
        let bound_now = bound + ((i128::from(old.far) * i128::from(n)) >> PUSH_BITS) as i64;
        let height = pair.resting_height(motion, normal, model);
        let (true_ratio, resting) = (ratio(0), ratio(height));
        if height < 0 {
            // This body is the ground the other rests on and takes nothing
            // from it, except where it moves towards the other: ground that
            // rises would lift any weight.
            planes.push(Plane { normal, bound: bound_now, stiff: split(resting) });
            planes.push(Plane { normal, bound: 0, stiff: split(true_ratio - resting) });
        } else {
            planes.push(Plane { normal, bound: bound_now, stiff: split(true_ratio) });
            if height > 0 {
                // The other is the ground, which takes everything, but again
                // only as far as it does not rise itself.
                let rises = along(normal, theirs).max(0);
                planes.push(Plane { normal, bound: bound - rises, stiff: split(resting - true_ratio) });
            }
        }
        Some(index)
    }

    /// The walls, seen from the body's (shifted) start.
    fn walls(&self, planes: &mut Vec<Plane>) {
        let shift = fine(self.state.shift);
        for a in 0..3 {
            for (limit, sign) in [(self.body.walls.min[a], 1), (self.body.walls.max[a], -1)] {
                if limit == i32::MIN || limit == i32::MAX {
                    continue;
                }
                let room = ((i64::from(limit) - i64::from(self.body.motion.pos[a])) << FINE_BITS) - shift[a];
                let mut normal = [0; 3];
                normal[a] = sign * UNIT;
                planes.push(Plane { normal, bound: room * sign, stiff: RIGID });
            }
        }
    }
}

/// How many units a body of mass `own` is pushed for every unit that one of
/// mass `other` gives way, in [`STIFF_BITS`]: the ratio of their shares in
/// `PairState::shares` at `height`.
///
/// Range: a mass is at most `u32::MAX`, so `other << STIFF_BITS` is below
/// 2^56 and its quotient is taken in 64 bits. With `height` 0 the second
/// quotient is `(ratio << 30) / 2^30`, the ratio itself: no division. Both
/// give what the 128-bit divisions gave (`stiffness_is_what_wide_division_gave`).
fn stiffness(other: i64, own: i64, height: i64) -> i64 {
    debug_assert!((0..=i64::from(u32::MAX)).contains(&other) && own > 0);
    let true_ratio = ((other << STIFF_BITS) / own).min(RIGID);
    if height == 0 {
        return true_ratio;
    }
    let (true_ratio, height, one) = (i128::from(true_ratio), i128::from(height), i128::from(UNIT));
    let (num, den) = if height < 0 {
        (true_ratio * (one + height), one + ((true_ratio * -height) >> STIFF_BITS))
    } else {
        ((true_ratio << UNIT_BITS) + (height << STIFF_BITS), one - height)
    };
    if den == 0 { RIGID } else { (num / den).min(i128::from(RIGID)) as i64 }
}

/// "Not farther than this": the body's displacement `x` should satisfy
/// `normal · x >= bound`. For every unit that is missing it is pushed along
/// `normal` by `stiff` units.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plane {
    pub normal: Fixed3,
    pub bound: i64,
    /// In [`STIFF_BITS`].
    pub stiff: i64,
}

impl Plane {
    /// How much is missing at `x`.
    #[inline]
    pub fn missing(&self, x: Fine3) -> i64 {
        (self.bound - along(self.normal, x)).clamp(0, MOST_MISSING)
    }

    /// The push for `missing`, in the units of `missing`.
    ///
    /// Range: a stiffness is from 0 to [`RIGID`], below 2^44, and `missing`
    /// from 0 to [`MOST_MISSING`], 2^42, so the product is below 2^86 and
    /// the push below 2^62: it fits an `i64`, and its products with a normal
    /// or a step are of two 64-bit numbers (`pushes_fit_at_the_ends`).
    #[inline]
    fn push(&self, missing: i64) -> i64 {
        debug_assert!((0..=RIGID).contains(&self.stiff) && (0..=MOST_MISSING).contains(&missing));
        ((i128::from(self.stiff) * i128::from(missing)) >> STIFF_BITS) as i64
    }
}

/// Fractional bits of a stiffness.
const STIFF_BITS: u32 = 24;

/// Stiffness of what does not give way: a million.
pub(crate) const RIGID: i64 = 1_000_000 << STIFF_BITS;

/// Farther than any two paths reach in a tick; keeps the sums in range.
const MOST_MISSING: i64 = 1 << (18 + FINE_BITS);

/// Most rounds of Newton's method; each finds which planes push. The sum
/// that is minimized is convex and piecewise quadratic, so it ends after a
/// few rounds.
const ROUNDS: usize = 24;

/// A step shorter than this ends the search: 1/131,072 of a unit.
const SHORT_STEP: i64 = 1 << (FINE_BITS - 17);

/// Fractional bits of the matrix in `balance` and `solve_symmetric`.
const MATRIX_BITS: u32 = 40;

/// Where all pushes balance: the `x` that minimizes
/// `|x - free|² + Σ stiff · missing²`. `guess`: where to begin looking. The
/// sums are of whole numbers, so the order of the planes does not matter.
pub(crate) fn balance(free: Fine3, guess: Fine3, planes: &[Plane], search: &mut Search) -> Fine3 {
    let mut x = guess;
    let Search { missing, missing_ahead, toward } = search;
    missing.clear();
    missing.extend(planes.iter().map(|p| p.missing(x)));
    for _ in 0..ROUNDS {
        // Gradient and (symmetric) matrix of second derivatives, halved.
        let mut g = sub(x, free).map(i128::from);
        let one = 1i128 << MATRIX_BITS;
        let mut h = [one, one, one, 0, 0, 0];
        for (p, &missing) in planes.iter().zip(missing.iter()) {
            if missing > 0 {
                let push = i128::from(p.push(missing));
                let n = p.normal;
                for k in 0..3 {
                    g[k] -= (push * i128::from(n[k])) >> UNIT_BITS;
                }
                let stiff = i128::from(p.stiff);
                let by = |a: usize, b: usize| (stiff * i128::from(n[a] * n[b])) >> (STIFF_BITS + 2 * UNIT_BITS - MATRIX_BITS);
                for (term, (a, b)) in h.iter_mut().zip([(0, 0), (1, 1), (2, 2), (0, 1), (1, 2), (2, 0)]) {
                    *term += by(a, b);
                }
            }
        }
        let step = solve_symmetric(h, g).map(|v| -v);
        if step.iter().all(|c| c.abs() < SHORT_STEP) {
            break;
        }
        let t = best_step(free, x, step, planes, missing, missing_ahead, toward);
        x = part_way(x, step, t);
        if t == 0 {
            break;
        }
        if t == UNIT {
            // The whole step was tried first: what is missing there is known.
            std::mem::swap(missing, missing_ahead);
        } else {
            missing.clear();
            missing.extend(planes.iter().map(|p| p.missing(x)));
        }
    }
    x
}

/// `x + t·step`, `t` in 2^30ths.
#[inline]
fn part_way(x: Fine3, step: Fine3, t: i64) -> Fine3 {
    [0, 1, 2].map(|k| x[k] + round_shift_wide(i128::from(step[k]) * i128::from(t), UNIT_BITS))
}

/// The `t` in `0..=UNIT` for which `x + t·step` is best. The slope along the
/// step grows with `t`, so halving finds about where it changes sign; the next
/// round does the rest. `missing`: what is missing at `x`, by plane;
/// `missing_ahead` is left with the same at `x + step`.
fn best_step(free: Fine3, x: Fine3, step: Fine3, planes: &[Plane], missing: &[i64], missing_ahead: &mut Vec<i64>, toward: &mut Vec<i64>) -> i64 {
    toward.clear();
    toward.extend(planes.iter().map(|p| along(p.normal, step)));
    let toward = &*toward;
    // The slope at `at`, where each plane misses what `missing` gives.
    let slope = |at: Fine3, missing: &[i64]| {
        let pushes = planes.iter().zip(missing).zip(toward);
        wide_dot(sub(at, free), step) - pushes.map(|((p, &missing), &toward)| i128::from(p.push(missing)) * i128::from(toward)).sum::<i128>()
    };
    let slope_at = |t: i64| {
        let at = part_way(x, step, t);
        let pushes = planes.iter().zip(toward);
        wide_dot(sub(at, free), step) - pushes.map(|(p, &toward)| i128::from(p.push(p.missing(at))) * i128::from(toward)).sum::<i128>()
    };
    let ahead = part_way(x, step, UNIT);
    missing_ahead.clear();
    missing_ahead.extend(planes.iter().map(|p| p.missing(ahead)));
    // The slope at the end is nothing but rounding if the step is right.
    if slope(ahead, missing_ahead) <= -(slope(x, missing) >> 20) {
        return UNIT;
    }
    let (mut lo, mut hi) = (0, UNIT);
    for halved in 0..UNIT_BITS {
        if halved >= 8 && lo > 0 {
            break;
        }
        let mid = (lo + hi) / 2;
        if slope_at(mid) > 0 { hi = mid } else { lo = mid }
    }
    lo
}

/// `h · v = g` for a symmetric positive matrix (xx, yy, zz, xy, yz, zx) in
/// [`MATRIX_BITS`]. Always eliminates the largest term left, so no factor is
/// above one and nothing overflows.
fn solve_symmetric(h: [i128; 6], g: [i128; 3]) -> Fine3 {
    /// Fractional bits of the factors.
    const FACTOR_BITS: u32 = 56;
    let [xx, yy, zz, xy, yz, zx] = h;
    let m = [[xx, xy, zx], [xy, yy, yz], [zx, yz, zz]];
    let largest = |a: usize, b: usize| if m[b][b] > m[a][a] { b } else { a };
    let i = largest(largest(0, 1), 2);
    let (mut j, mut k) = ((i + 1) % 3, (i + 2) % 3);
    let factor = |v: i128, pivot: i128| (v << FACTOR_BITS) / pivot;
    let times = |factor: i128, v: i128| (factor * v) >> FACTOR_BITS;
    let (mut lj, mut lk) = (factor(m[i][j], m[i][i]), factor(m[i][k], m[i][i]));
    let mut djj = m[j][j] - times(lj, m[i][j]);
    let mut dkk = m[k][k] - times(lk, m[i][k]);
    let djk = m[j][k] - times(lj, m[i][k]);
    if dkk > djj {
        (j, k, lj, lk, djj, dkk) = (k, j, lk, lj, dkk, djj);
    }
    let l = factor(djk, djj);
    let dkk = dkk - times(l, djk);
    let over = |v: i128, pivot: i128| quotient(v, pivot, MATRIX_BITS);
    let gj = g[j] - times(lj, g[i]);
    let gk = g[k] - times(lk, g[i]) - times(l, gj);
    let vk = over(gk, dkk);
    let vj = over(gj, djj) - times(l, vk);
    let vi = over(g[i], m[i][i]) - times(lj, vj) - times(lk, vk);
    let mut v = [0; 3];
    (v[i], v[j], v[k]) = (vi as i64, vj as i64, vk as i64);
    v
}

#[cfg(test)]
mod tests {
    use crate::fine::FINE;
    use super::*;
    use crate::fixed::unit;

    fn plane(toward: Fixed3, bound: i64, stiff: i64) -> Plane {
        Plane { normal: unit(toward).unwrap(), bound: bound * FINE, stiff: stiff << STIFF_BITS }
    }

    #[test]
    fn what_asks_for_nothing_does_not_push() {
        let planes = [plane([1, 0, 0], -5, 1_000), plane([0, 1, 0], 1, 1_000_000)];
        let free = [3, 2, 1].map(|c| c * FINE);
        assert_eq!(balance(free, [0; 3], &planes, &mut Search::default()), free);
    }

    /// Between two equally stiff ones it ends in the middle, and it moves
    /// aside if they press at an angle.
    #[test]
    fn pushes_balance() {
        let x = balance([0; 3], [0; 3], &[plane([1, 0, 0], 300, 1_000), plane([-1, 0, 0], 0, 1_000)], &mut Search::default());
        assert!((x[0] - 150 * FINE).abs() < FINE / 10, "{x:?}");
        let x = balance([0; 3], [0; 3], &[plane([3, 4, 0], 80, 1_000_000), plane([-3, 4, 0], 80, 1_000_000)], &mut Search::default());
        assert!(x[0].abs() < FINE / 100 && (x[1] - 100 * FINE).abs() < FINE / 100, "{x:?}");
    }

    /// `stiffness` is the ratio of the two shares, also where the shares
    /// themselves have few digits left.
    #[test]
    fn stiffness_follows_the_shares() {
        let one = 1i64 << STIFF_BITS;
        assert_eq!(stiffness(1_000, 1, 0), 1_000 * one);
        assert_eq!(stiffness(3, 7, 0), 3 * one / 7);
        assert_eq!((stiffness(5, 1, UNIT), stiffness(5, 1, -UNIT)), (RIGID, 0));
        // Shares 5/6 and 1/6; half of the rest goes over: 11/12 and 1/12.
        assert_eq!(stiffness(5, 1, UNIT / 2), 11 * one);
        assert!((stiffness(5, 1, -UNIT / 2) - 5 * one / 7).abs() <= 1);
        assert_eq!(stiffness(u32::MAX.into(), 1, 0), RIGID);
    }

    /// `stiffness` as it was computed with 128-bit divisions throughout.
    fn stiffness_wide(other: i64, own: i64, height: i64) -> i64 {
        let true_ratio = (i128::from(other) << STIFF_BITS) / i128::from(own);
        let (true_ratio, height, one) = (true_ratio.min(i128::from(RIGID)), i128::from(height), i128::from(UNIT));
        let (num, den) = if height < 0 {
            (true_ratio * (one + height), one + ((true_ratio * -height) >> STIFF_BITS))
        } else {
            ((true_ratio << UNIT_BITS) + (height << STIFF_BITS), one - height)
        };
        if den == 0 { RIGID } else { (num / den).min(i128::from(RIGID)) as i64 }
    }

    /// The narrow division gives the same bits at the ends of every range:
    /// the least and greatest masses, and heights from -1 to 1.
    #[test]
    fn stiffness_is_what_wide_division_gave() {
        let most = i64::from(u32::MAX);
        let masses = [1, 2, 3, 7, 1_000, 999_999, 1_000_000, 1_000_001, (1 << 31) - 1, 1 << 31, most - 1, most];
        let heights = [-UNIT, -UNIT + 1, -UNIT / 2, -1, 0, 1, UNIT / 3, UNIT / 2, UNIT - 1, UNIT];
        let mut h = 3u64;
        let mut next = |span: i64| {
            h = h.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (h >> 33) as i64 % span
        };
        let random: Vec<(i64, i64, i64)> = (0..20_000).map(|_| (1 + next(most), 1 + next(most), next(2 * UNIT + 1) - UNIT)).collect();
        let (masses, heights) = (&masses, &heights);
        let edges = masses.iter().flat_map(|&a| masses.iter().flat_map(move |&b| heights.iter().map(move |&h| (a, b, h))));
        for (other, own, height) in edges.chain(random) {
            assert_eq!(stiffness(other, own, height), stiffness_wide(other, own, height), "{other} / {own} at {height}");
        }
    }

    /// `balance` as it was before it kept what is missing at each plane from
    /// one step to the next: everything is worked out where it is needed.
    fn balance_plainly(free: Fine3, guess: Fine3, planes: &[Plane]) -> Fine3 {
        let pushed = |p: &Plane, at: Fine3| (i128::from(p.stiff) * i128::from(p.missing(at))) >> STIFF_BITS;
        let mut x = guess;
        for _ in 0..ROUNDS {
            let mut g = sub(x, free).map(i128::from);
            let one = 1i128 << MATRIX_BITS;
            let mut h = [one, one, one, 0, 0, 0];
            for p in planes.iter().filter(|p| p.missing(x) > 0) {
                let n = p.normal;
                for k in 0..3 {
                    g[k] -= (pushed(p, x) * i128::from(n[k])) >> UNIT_BITS;
                }
                let by = |a: usize, b: usize| (i128::from(p.stiff) * i128::from(n[a] * n[b])) >> (STIFF_BITS + 2 * UNIT_BITS - MATRIX_BITS);
                for (term, (a, b)) in h.iter_mut().zip([(0, 0), (1, 1), (2, 2), (0, 1), (1, 2), (2, 0)]) {
                    *term += by(a, b);
                }
            }
            let step = solve_symmetric(h, g).map(|v| -v);
            if step.iter().all(|c| c.abs() < SHORT_STEP) {
                break;
            }
            let slope = |t: i64| {
                let at = part_way(x, step, t);
                let pushes: i128 = planes.iter().map(|p| pushed(p, at) * i128::from(along(p.normal, step))).sum();
                wide_dot(sub(at, free), step) - pushes
            };
            let mut t = UNIT;
            if slope(UNIT) > -(slope(0) >> 20) {
                let (mut lo, mut hi) = (0, UNIT);
                for halved in 0..UNIT_BITS {
                    if halved >= 8 && lo > 0 {
                        break;
                    }
                    let mid = (lo + hi) / 2;
                    if slope(mid) > 0 { hi = mid } else { lo = mid }
                }
                t = lo;
            }
            x = part_way(x, step, t);
            if t == 0 {
                break;
            }
        }
        x
    }

    /// The greatest stiffness times the most that can be missing fits.
    #[test]
    fn pushes_fit_at_the_ends() {
        let stiffest = Plane { normal: [UNIT, 0, 0], bound: 4 * MOST_MISSING, stiff: RIGID };
        let missing = stiffest.missing([0; 3]);
        assert_eq!(missing, MOST_MISSING);
        let exact = (i128::from(RIGID) * i128::from(MOST_MISSING)) >> STIFF_BITS;
        assert_eq!(i128::from(stiffest.push(missing)), exact);
        assert!(exact < 1 << 62);
        assert_eq!(Plane { stiff: 0, ..stiffest }.push(missing), 0);
        // Against rigid planes that ask for the most, the search still ends.
        let planes = [stiffest, Plane { normal: [0, -UNIT, 0], ..stiffest }, Plane { normal: [0, 0, UNIT], bound: 0, stiff: 1 }];
        let far = balance([0; 3], [0; 3], &planes, &mut Search::default());
        assert_eq!(far, balance_plainly([0; 3], [0; 3], &planes));
    }

    /// The result is the least of a convex sum: no small step makes it less.
    #[test]
    fn nothing_near_is_better() {
        let mut next = {
            let mut h = 7u64;
            move |span: i64| {
                h = h.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (h >> 33) as i64 % span - span / 2
            }
        };
        let mut search = Search::default();
        for case in 0..2_000 {
            let planes: Vec<Plane> = (0..1 + case % 9)
                .map(|_| {
                    let toward = [next(20_000), next(20_000), next(20_000) | 1];
                    let stiff = 10i64.pow((next(6) + 3) as u32) * (1 + (next(8) + 4));
                    plane(toward, next(2_000), stiff.min(1_000_000))
                })
                .collect();
            let free = [next(2_000), next(2_000), next(2_000)].map(|c| c * FINE);
            // In 2^32nds of a square unit, finer than the steps below ask for.
            let cost = |x: Fine3| {
                let moved = wide_dot(sub(x, free), sub(x, free)) >> 16;
                let squares = |p: &Plane| ((i128::from(p.missing(x)).pow(2) >> 16) * i128::from(p.stiff)) >> STIFF_BITS;
                moved + planes.iter().map(squares).sum::<i128>()
            };
            let x = balance(free, [0; 3], &planes, &mut search);
            let again = balance(free, free, &planes, &mut search);
            assert_eq!((x, again), (balance_plainly(free, [0; 3], &planes), balance_plainly(free, free, &planes)), "case {case}");
            assert!((0..3).all(|k| (x[k] - again[k]).abs() < FINE / 100), "case {case}: {x:?} or {again:?}, by where the search began");
            for a in 0..3 {
                for by in [-FINE / 2, FINE / 2] {
                    let mut near = x;
                    near[a] += by;
                    assert!(cost(near) >= cost(x), "case {case}: {x:?} is not the best, {near:?} is better");
                }
            }
        }
    }
}
