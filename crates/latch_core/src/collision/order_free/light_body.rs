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
use super::fixed::{add, sub, to_f32, to_fixed, Fixed3};
use super::pair_push::PairState;
use super::solver::PassState;
use crate::collision::parts::{match_room, Scratch};
use crate::collision::sphere_kernel::ContactModel;
use crate::collision::sweep_toi::first_touch;
use crate::collision::vec3::{dot, scale};

/// From this mass ratio on the lighter body of a pair works out the push.
/// Nearer to 1, solving the pair alone does well.
const MUCH_HEAVIER: f32 = 2.0;

/// A light body finds contacts it runs into only because others push it in
/// up to this many rounds; the next pass finds the rest.
const CONTACT_ROUNDS: usize = 4;

pub(crate) fn is_light_for(light: &Body, heavy: &Body) -> bool {
    heavy.mass >= light.mass * MUCH_HEAVIER
}

/// The push of a light body on a heavier one's momentum.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Press {
    /// From the heavier body to the light one.
    normal: [f32; 3],
    /// How far the push moves the heavier body, against `normal`.
    far: f32,
    /// The same as a displacement.
    pub push: Fixed3,
    /// How `push` differs from the one a pass earlier, which is the one the
    /// heavier body has taken so far.
    change: Fixed3,
}

impl Press {
    /// What a tick could never leave behind: read by mistake, it shows.
    #[cfg(test)]
    pub const GARBAGE: Self = Self { normal: [9_999.0; 3], far: 123_456_789.0, push: [-55_555; 3], change: [77_777; 3] };

    pub fn pushes(&self) -> bool {
        self.far > 0.0
    }

    fn followed_by(&self, normal: [f32; 3], far: f32) -> Self {
        let push = to_fixed(scale(normal, -far));
        Self { normal, far, push, change: sub(push, self.push) }
    }
}

/// A heavier neighbour as the previous pass left it.
pub(crate) struct Heavier {
    /// Where the light body's list has this relation.
    pub entry: usize,
    /// Its momentum, as a displacement.
    pub off: Fixed3,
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

/// Temporary storage of one thread.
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
    missing: Vec<f64>,
    /// The same at the end of the step being tried.
    missing_ahead: Vec<f64>,
    /// How far the step goes along each plane's normal.
    toward: Vec<f64>,
}

impl Scratch for Contacts {
    fn match_room(&mut self, other: &Self) {
        let Self { planes, walls, pushing, search: Search { missing, missing_ahead, toward } } = self;
        match_room(planes, &other.planes);
        match_room(walls, &other.walls);
        match_room(pushing, &other.pushing);
        // The first two change places.
        for list in [missing, missing_ahead] {
            match_room(list, &other.search.missing);
            match_room(list, &other.search.missing_ahead);
        }
        match_room(toward, &other.search.toward);
    }
}

impl Light<'_> {
    /// Solve the contacts with all `heavier` neighbours. Returns what their
    /// pushes add to the light body's momentum, and leaves them theirs in
    /// `press` (by entry).
    pub(super) fn press(&self, heavier: &mut [Heavier], press: &mut [Press], model: &ContactModel, contacts: &mut Contacts) -> Fixed3 {
        // Sums of floats depend on their order.
        heavier.sort_unstable_by_key(|h| h.pair.other.key);
        let free = units(self.free);
        let mut x = units(self.state.off);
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
                let met = wall.missing(x) > 0.0;
                if met {
                    planes.push(*wall);
                }
                !met
            });
            if round > 0 && planes.len() == known {
                break;
            }
            x = balance(free, x, planes, search);
        }
        for (h, at) in heavier.iter().zip(pushing.iter().copied()) {
            let (normal, far) = match at {
                Some(p) if !h.pair.other.fixed => (planes[p].normal, planes[p].missing(x) as f32 / h.pair.other.off_pushes),
                _ => ([0.0; 3], 0.0),
            };
            press[h.entry] = self.pressed[h.entry].followed_by(normal, far);
        }
        [0, 1, 2].map(|k| ((x[k] - free[k]) * 256.0).round() as i64)
    }

    /// If the light body, moving by `x`, touches `h`, add what that asks of
    /// it to `planes`. Returns the index of the plane whose push `h` takes.
    fn add_contact(&self, h: &Heavier, x: [f64; 3], model: &ContactModel, planes: &mut Vec<Plane>) -> Option<usize> {
        let (pair, old) = (&h.pair, &self.pressed[h.entry]);
        // The heavier one has not taken the last change yet, but will.
        let its_off = add(h.off, old.change);
        let theirs = units(its_off);
        let motion = [0, 1, 2].map(|k| (x[k] - theirs[k]) as f32);
        let normal = match first_touch(pair.start, motion, pair.reach) {
            Some((_, at)) => pair.unit(at),
            // They do not meet any more because this push keeps them apart.
            None if old.pushes() => old.normal,
            None => return None,
        };
        // Standing still, the other leaves this room along the normal.
        let room = f64::from(pair.target() - dot(pair.start, normal));
        let bound = room + along(normal, theirs);
        let index = planes.len();
        if pair.other.fixed {
            planes.push(Plane { normal, bound, stiff: RIGID });
            return Some(index);
        }
        // `n` contacts push the heavier one; each is given a part of its mass.
        let n = f64::from(pair.other.off_pushes);
        let ratio = |height: f32| {
            let (mine, _) = pair.shares([pair.other.mass, pair.me.mass], height, (1.0, 1.0));
            if mine < 1.0 { f64::from(mine / (1.0 - mine)) } else { RIGID }
        };
        // The push it has already taken is open to change too.
        let bound_now = bound + f64::from(old.far) * n;
        let height = pair.resting_height(motion, normal, model);
        let true_ratio = ratio(0.0);
        let resting = if height == 0.0 { true_ratio } else { ratio(height) };
        if height < 0.0 {
            // This body is the ground the other rests on and takes nothing
            // from it, except where it moves towards the other: ground that
            // rises would lift any weight.
            planes.push(Plane { normal, bound: bound_now, stiff: (resting / n).min(RIGID) });
            planes.push(Plane { normal, bound: 0.0, stiff: ((true_ratio - resting) / n).min(RIGID) });
        } else {
            planes.push(Plane { normal, bound: bound_now, stiff: (true_ratio / n).min(RIGID) });
            if height > 0.0 {
                // The other is the ground, which takes everything, but again
                // only as far as it does not rise itself.
                let rises = dot(to_f32(its_off), normal).max(0.0);
                planes.push(Plane { normal, bound: bound - f64::from(rises), stiff: ((resting - true_ratio) / n).min(RIGID) });
            }
        }
        Some(index)
    }

    /// The walls, seen from the body's (shifted) start.
    fn walls(&self, planes: &mut Vec<Plane>) {
        let shift = units(self.state.shift);
        for a in 0..3 {
            for (limit, sign) in [(self.body.walls.min[a], 1.0f32), (self.body.walls.max[a], -1.0)] {
                if limit == i32::MIN || limit == i32::MAX {
                    continue;
                }
                let room = (i64::from(limit) - i64::from(self.body.motion.pos[a])) as f64 - shift[a];
                let mut normal = [0.0; 3];
                normal[a] = sign;
                planes.push(Plane { normal, bound: room * f64::from(sign), stiff: RIGID });
            }
        }
    }
}

fn units(v: Fixed3) -> [f64; 3] {
    v.map(|c| c as f64 / 256.0)
}

/// "Not farther than this": the body's displacement `x` should satisfy
/// `normal · x >= bound`. For every unit that is missing it is pushed along
/// `normal` by `stiff` units.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plane {
    pub normal: [f32; 3],
    pub bound: f64,
    pub stiff: f64,
}

impl Plane {
    /// How much is missing at `x`.
    #[inline]
    pub fn missing(&self, x: [f64; 3]) -> f64 {
        (self.bound - along(self.normal, x)).max(0.0)
    }
}

/// Stiffness of what does not give way.
pub(crate) const RIGID: f64 = 1e6;

/// Most rounds of Newton's method; each finds which planes push. The sum
/// that is minimized is convex and piecewise quadratic, so it ends after a
/// few rounds, exactly.
const ROUNDS: usize = 24;

#[inline]
pub(crate) fn along(n: [f32; 3], x: [f64; 3]) -> f64 {
    f64::from(n[0]) * x[0] + f64::from(n[1]) * x[1] + f64::from(n[2]) * x[2]
}

/// Where all pushes balance: the `x` that minimizes
/// `|x - free|² + Σ stiff · missing²`. `guess`: where to begin looking. The
/// planes must come in an order that does not depend on storage.
pub(crate) fn balance(free: [f64; 3], guess: [f64; 3], planes: &[Plane], search: &mut Search) -> [f64; 3] {
    let Search { missing, missing_ahead, toward } = search;
    let mut x = guess;
    missing.clear();
    missing.extend(planes.iter().map(|p| p.missing(x)));
    for _ in 0..ROUNDS {
        // Gradient and (symmetric) matrix of second derivatives, halved.
        let mut g = [x[0] - free[0], x[1] - free[1], x[2] - free[2]];
        let mut h = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        for (p, &missing) in planes.iter().zip(missing.iter()) {
            if missing > 0.0 {
                let n = p.normal.map(f64::from);
                for k in 0..3 {
                    g[k] -= p.stiff * missing * n[k];
                    h[k] += p.stiff * n[k] * n[k];
                }
                h[3] += p.stiff * n[0] * n[1];
                h[4] += p.stiff * n[1] * n[2];
                h[5] += p.stiff * n[2] * n[0];
            }
        }
        let step = solve_symmetric(h, g).map(|v| -v);
        let length_sq = step[0] * step[0] + step[1] * step[1] + step[2] * step[2];
        if length_sq < 1e-10 {
            break;
        }
        let t = best_step(free, x, step, planes, missing, missing_ahead, toward);
        x = [0, 1, 2].map(|k| x[k] + t * step[k]);
        if t == 0.0 {
            break;
        }
        if t == 1.0 {
            // The whole step was tried first: what is missing there is known.
            std::mem::swap(missing, missing_ahead);
        } else {
            missing.clear();
            missing.extend(planes.iter().map(|p| p.missing(x)));
        }
    }
    x
}

/// The `t` in `0..=1` for which `x + t·step` is best. The slope along the
/// step grows with `t`, so halving finds about where it changes sign; the next
/// round does the rest. `missing`: what is missing at `x`, by plane;
/// `missing_ahead` is left with the same at `x + step`.
fn best_step(
    free: [f64; 3],
    x: [f64; 3],
    step: [f64; 3],
    planes: &[Plane],
    missing: &[f64],
    missing_ahead: &mut Vec<f64>,
    toward: &mut Vec<f64>,
) -> f64 {
    toward.clear();
    toward.extend(planes.iter().map(|p| along(p.normal, step)));
    let part_way = |t: f64| [0, 1, 2].map(|k| x[k] + t * step[k]);
    let begin = |at: [f64; 3]| (0..3).map(|k| (at[k] - free[k]) * step[k]).sum::<f64>();
    // The slope at `at`, where each plane misses what `missing` gives.
    let slope = |at: [f64; 3], missing: &[f64]| {
        let pushes = planes.iter().zip(missing).zip(toward.iter());
        pushes.fold(begin(at), |sum, ((p, missing), toward)| sum - p.stiff * missing * toward)
    };
    let slope_at = |t: f64| {
        let at = part_way(t);
        planes.iter().zip(toward.iter()).fold(begin(at), |sum, (p, toward)| sum - p.stiff * p.missing(at) * toward)
    };
    let ahead = part_way(1.0);
    missing_ahead.clear();
    missing_ahead.extend(planes.iter().map(|p| p.missing(ahead)));
    if slope(ahead, missing_ahead) <= -1e-9 * slope(x, missing) {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for halved in 0..60 {
        if halved >= 8 && lo > 0.0 {
            break;
        }
        let mid = 0.5 * (lo + hi);
        if slope_at(mid) > 0.0 { hi = mid } else { lo = mid }
    }
    lo
}

/// `h · v = g` for a symmetric positive matrix (xx, yy, zz, xy, yz, zx).
fn solve_symmetric(h: [f64; 6], g: [f64; 3]) -> [f64; 3] {
    let [a, d, f, b, e, c] = h;
    let (l1, l2) = (b / a, c / a);
    let d2 = d - l1 * b;
    let e2 = e - l1 * c;
    let l3 = e2 / d2;
    let f3 = f - l2 * c - l3 * e2;
    let y = [g[0], g[1] - l1 * g[0], 0.0];
    let z2 = g[2] - l2 * y[0] - l3 * y[1];
    let z = z2 / f3;
    let yy = y[1] / d2 - l3 * z;
    let xx = y[0] / a - l1 * yy - l2 * z;
    [xx, yy, z]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `balance` when nothing is kept from one step to the next.
    fn balance_plainly(free: [f64; 3], guess: [f64; 3], planes: &[Plane]) -> [f64; 3] {
        let mut x = guess;
        for _ in 0..ROUNDS {
            // Gradient and (symmetric) matrix of second derivatives, halved.
            let mut g = [x[0] - free[0], x[1] - free[1], x[2] - free[2]];
            let mut h = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
            for p in planes {
                let missing = p.missing(x);
                if missing > 0.0 {
                    let n = p.normal.map(f64::from);
                    for k in 0..3 {
                        g[k] -= p.stiff * missing * n[k];
                        h[k] += p.stiff * n[k] * n[k];
                    }
                    h[3] += p.stiff * n[0] * n[1];
                    h[4] += p.stiff * n[1] * n[2];
                    h[5] += p.stiff * n[2] * n[0];
                }
            }
            let step = solve_symmetric(h, g).map(|v| -v);
            let length_sq = step[0] * step[0] + step[1] * step[1] + step[2] * step[2];
            if length_sq < 1e-10 {
                break;
            }
            let t = best_step_plainly(free, x, step, planes);
            x = [0, 1, 2].map(|k| x[k] + t * step[k]);
            if t == 0.0 {
                break;
            }
        }
        x
    }

    /// The `t` in `0..=1` for which `x + t·step` is best. The slope along the
    /// step grows with `t`, so halving finds about where it changes sign; the next
    /// round does the rest.
    fn best_step_plainly(free: [f64; 3], x: [f64; 3], step: [f64; 3], planes: &[Plane]) -> f64 {
        let slope = |t: f64| {
            let at = [0, 1, 2].map(|k| x[k] + t * step[k]);
            let mut sum = (0..3).map(|k| (at[k] - free[k]) * step[k]).sum::<f64>();
            for p in planes {
                sum -= p.stiff * p.missing(at) * along(p.normal, step);
            }
            sum
        };
        if slope(1.0) <= -1e-9 * slope(0.0) {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for halved in 0..60 {
            if halved >= 8 && lo > 0.0 {
                break;
            }
            let mid = 0.5 * (lo + hi);
            if slope(mid) > 0.0 { hi = mid } else { lo = mid }
        }
        lo
    }

    fn plane(normal: [f32; 3], bound: f64, stiff: f64) -> Plane {
        Plane { normal, bound, stiff }
    }

    #[test]
    fn what_asks_for_nothing_does_not_push() {
        let planes = [plane([1.0, 0.0, 0.0], -5.0, 1_000.0), plane([0.0, 1.0, 0.0], 1.0, RIGID)];
        assert_eq!(balance([3.0, 2.0, 1.0], [0.0; 3], &planes, &mut Search::default()), [3.0, 2.0, 1.0]);
    }

    /// Between two equally stiff ones it ends in the middle, and it moves
    /// aside if they press at an angle.
    #[test]
    fn pushes_balance() {
        let x = balance([0.0; 3], [0.0; 3], &[plane([1.0, 0.0, 0.0], 300.0, 1_000.0), plane([-1.0, 0.0, 0.0], 0.0, 1_000.0)], &mut Search::default());
        assert!((x[0] - 150.0).abs() < 0.1, "{x:?}");
        let x = balance([0.0; 3], [0.0; 3], &[plane([0.6, 0.8, 0.0], 80.0, RIGID), plane([-0.6, 0.8, 0.0], 80.0, RIGID)], &mut Search::default());
        assert!(x[0].abs() < 0.01 && (x[1] - 100.0).abs() < 0.01, "{x:?}");
    }

    /// The result is the least of a convex sum: no small step makes it less.
    #[test]
    fn nothing_near_is_better() {
        let mut next = {
            let mut h = 7u64;
            move |span: f64| {
                h = h.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                ((h >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * span
            }
        };
        for case in 0..2_000 {
            let planes: Vec<Plane> = (0..1 + case % 9)
                .map(|_| {
                    let v = [next(2.0), next(2.0), next(2.0)];
                    let len = along([1.0; 3], v.map(|c| c * c)).sqrt().max(1e-3);
                    plane(v.map(|c| (c / len) as f32), next(2_000.0), 10f64.powf(2.5 + next(5.0)))
                })
                .collect();
            let free = [next(2_000.0), next(2_000.0), next(2_000.0)];
            let cost = |x: [f64; 3]| {
                let moved: f64 = (0..3).map(|k| (x[k] - free[k]).powi(2)).sum();
                moved + planes.iter().map(|p| p.stiff * p.missing(x).powi(2)).sum::<f64>()
            };
            let x = balance(free, [0.0; 3], &planes, &mut Search::default());
            assert_eq!(x, balance_plainly(free, [0.0; 3], &planes), "case {case}");
            let again = balance(free, free, &planes, &mut Search::default());
            assert!((0..3).all(|k| (x[k] - again[k]).abs() < 0.01), "case {case}: {x:?} or {again:?}, by where the search began");
            for a in 0..3 {
                for by in [-0.5, 0.5] {
                    let mut near = x;
                    near[a] += by;
                    assert!(cost(near) >= cost(x), "case {case}: {x:?} is not the best, {near:?} is better");
                }
            }
        }
    }
}
