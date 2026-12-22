//! EXPERIMENT: the region solve of `region_solve.rs` and `sphere_kernel.rs`
//! with floats inside, whole numbers at both ends.
//!
//! In: the region buffer as `load` fills it (whole numbers). Each grain's
//! shift and displacement become floats, in 1/256 unit, measured from the
//! grain's own stored start, so they stay small wherever the grain is in
//! the world. The offset between two neighbours' starts is subtracted as
//! whole numbers first, then converted: exact. Positions themselves never
//! become floats.
//!
//! Out: shift, displacement, velocity and held-back momentum of the owned
//! grains go back to 1/256 unit with [`nearest`], once, when the sweeps are
//! done. The rest check and the write-back read those whole numbers.
//!
//! Same bits: the sweeps run in the same fixed order as the whole-number
//! solve (grains by local index, neighbours by list position), each region
//! on one thread, and use only what `real.rs` allows.
//!
//! No NaN, infinity or subnormal can come up:
//! - every division has a divisor checked to be above zero, every root an
//!   argument checked to be at or above zero;
//! - [`tidy`] keeps every stored component at zero or between [`SMALLEST`]
//!   and [`FARTHEST`] in size, after every change, so sums, products and
//!   squares of stored values stay far inside the range of `f32`
//!   (see `docs/float-inside.md` for the bounds);
//! - `RegionResolver` refuses to run when the thread's float mode is not
//!   the standard one (`real::float_mode_is_standard`).

use super::fallback_normal::fallback_normal;
use super::real::{add, dot, nearest, ratio, scale, sub, Real, Real3};
use super::region_buffer::RegionBuffer;
use super::region_solve::contact_model;
use super::{BoxWalls, SphereParams};
use crate::fixed::{Fixed3, FARTHEST_PUSH, ONE, UNIT};

/// Sweeps that move start points out of overlaps before the swept solve.
const START_SWEEPS: usize = 2;

/// A component smaller than this (2^-20 of 1/256 unit) is set to zero.
const SMALLEST_BITS: i64 = 20;

/// Float copies of what the sweeps change, kept across ticks as scratch.
#[derive(Default)]
pub(crate) struct FloatWork<R> {
    shift: Vec<Real3<R>>,
    off: Vec<Real3<R>>,
    disp: Vec<Real3<R>>,
    held_back: Vec<Real3<R>>,
}

struct Model<R> {
    reach: R,
    reach_sq: R,
    friction: R,
    up: Real3<R>,
    resting_sq: R,
    envelope: R,
    smallest: R,
    farthest: R,
}

struct Mover<R> {
    shift: Real3<R>,
    off: Real3<R>,
    touched: bool,
}

struct Neighbour<R> {
    rel_start: Real3<R>,
    shift: Real3<R>,
    off: Real3<R>,
    fixed: bool,
    halo: bool,
    airborne: bool,
    faster: bool,
    rows: (u32, u32),
}

#[inline(always)]
fn real3<R: Real>(v: Fixed3) -> Real3<R> {
    [R::from_i64(v[0]), R::from_i64(v[1]), R::from_i64(v[2])]
}

/// A whole number of [`UNIT`]ths as a float share.
#[inline]
fn share_of<R: Real>(units: i64) -> R {
    R::from_i64(units) / R::from_i64(UNIT)
}

impl<R: Real> Model<R> {
    fn new(params: &SphereParams) -> Self {
        let fixed = contact_model(params);
        let reach = R::from_i64(fixed.reach);
        Self {
            reach,
            reach_sq: reach * reach,
            friction: share_of(fixed.friction),
            up: [share_of(fixed.up[0]), share_of(fixed.up[1]), share_of(fixed.up[2])],
            resting_sq: R::from_i64(fixed.resting_sq),
            envelope: R::from_i64(i64::from(params.contact_margin) * (ONE / 2)),
            smallest: R::ONE / R::from_i64(1 << SMALLEST_BITS),
            farthest: R::from_i64(FARTHEST_PUSH),
        }
    }

    /// Zero for what is too small to matter, the farthest push for what is
    /// too large to be real: every stored component is `0` or within
    /// `smallest..=farthest` in size.
    #[inline(always)]
    fn tidy(&self, v: Real3<R>) -> Real3<R> {
        [0, 1, 2].map(|a| {
            let c = v[a];
            if c > self.farthest {
                self.farthest
            } else if c < -self.farthest {
                -self.farthest
            } else if c < self.smallest && c > -self.smallest {
                R::ZERO
            } else {
                c
            }
        })
    }

    /// See `sphere_kernel::ContactModel::share`.
    #[inline(always)]
    fn share(&self, nb: &Neighbour<R>, n: Real3<R>, q: Real3<R>, shock: bool) -> R {
        if nb.fixed {
            return R::ONE;
        }
        if !shock && dot(q, q) > self.resting_sq {
            return match (nb.halo, nb.faster) {
                (false, _) => R::HALF,
                (true, true) => R::ZERO,
                (true, false) => R::ONE,
            };
        }
        let height = dot(n, self.up);
        let height = if height > R::HALF {
            R::HALF
        } else if height < -R::HALF {
            -R::HALF
        } else {
            height
        };
        R::HALF + height
    }
}

impl<R: Real> Neighbour<R> {
    #[cold]
    fn fallback(&self) -> Real3<R> {
        let n = fallback_normal(u64::from(self.rows.0), u64::from(self.rows.1));
        [share_of(n[0]), share_of(n[1]), share_of(n[2])]
    }

    /// Length and unit vector of `v`, whose squared length is `len_sq`.
    #[inline(always)]
    fn length_and_unit(&self, v: Real3<R>, len_sq: R) -> (R, Real3<R>) {
        if len_sq > R::ZERO {
            let len = len_sq.root();
            (len, scale(v, R::ONE / len))
        } else {
            (R::ZERO, self.fallback())
        }
    }
}

/// See `sphere_kernel::separate_starts`.
#[inline(always)]
fn separate_starts<R: Real>(mover: &mut Mover<R>, nb: &Neighbour<R>, model: &Model<R>) {
    let s = add(nb.rel_start, sub(mover.shift, nb.shift));
    let s_sq = dot(s, s);
    if s_sq >= model.reach_sq {
        return;
    }
    let (apart, n) = nb.length_and_unit(s, s_sq);
    let overlap = model.reach - apart;
    let q = sub(mover.off, nb.off);
    mover.shift = model.tidy(add(mover.shift, scale(n, overlap * model.share(nb, n, q, true))));
}

/// See `sphere_kernel::guessed_end`.
#[inline(always)]
fn guessed_end<R: Real>(nb: &Neighbour<R>, s: Real3<R>, mover_off: Real3<R>, model: &Model<R>) -> Real3<R> {
    if !nb.halo || nb.fixed {
        return nb.off;
    }
    let len_sq = dot(nb.off, nb.off);
    if len_sq <= model.resting_sq {
        return nb.off;
    }
    if nb.airborne {
        let apart = sub(mover_off, nb.off);
        if dot(apart, apart) <= model.resting_sq {
            return nb.off;
        }
    }
    if len_sq <= R::ZERO {
        return nb.off; // only without gravity: resting_sq is zero then
    }
    let end = add(s, mover_off);
    scale(nb.off, ratio(dot(end, nb.off), len_sq))
}

/// See `sweep_toi::first_touch`. Returns `(touching at the start, centre
/// offset at the first touch, its squared length)`.
#[inline(always)]
fn first_touch<R: Real>(s: Real3<R>, q: Real3<R>, model: &Model<R>) -> Option<(bool, Real3<R>, R)> {
    let s_sq = dot(s, s);
    let c = s_sq - model.reach_sq;
    if c <= R::ZERO {
        return Some((true, s, s_sq));
    }
    let closing = -dot(s, q);
    if closing <= R::ZERO {
        return None; // not approaching
    }
    let a = dot(q, q);
    let disc = closing * closing - a * c;
    if disc < R::ZERO {
        return None; // closest approach stays beyond reach
    }
    // The first root of a t^2 - 2 closing t + c, in the form that subtracts nothing.
    let along = closing + disc.root();
    if c > along {
        return None; // would touch after this tick
    }
    let at = add(s, scale(q, c / along));
    Some((false, at, dot(at, at)))
}

/// See `sphere_kernel::respond`.
#[inline(always)]
fn respond<R: Real>(mover: &mut Mover<R>, nb: &Neighbour<R>, model: &Model<R>, last: bool) {
    let s = add(nb.rel_start, sub(mover.shift, nb.shift));
    let nb_off = guessed_end(nb, s, mover.off, model);
    let q = sub(mover.off, nb_off);
    let Some((at_start, at, at_sq)) = first_touch(s, q, model) else {
        return;
    };
    mover.touched = true;
    let (apart, n) = nb.length_and_unit(at, at_sq);
    let target = if at_start && apart < model.reach { apart } else { model.reach };
    let share = model.share(nb, n, q, last);
    if share == R::ZERO {
        return;
    }
    let missing = target - dot(add(s, q), n);
    if missing > R::ZERO {
        mover.off = add(mover.off, scale(n, missing * share));
    }
    if last {
        let rel = sub(mover.off, nb_off);
        let tangent = sub(rel, scale(n, dot(rel, n)));
        mover.off = sub(mover.off, scale(tangent, model.friction * share));
    }
    mover.off = model.tidy(mover.off);
}

/// Is `off` within `radius` of the segment `0..disp`? If not: the nearest
/// point of the segment, the vector from it to `off` and its squared length.
#[inline(always)]
fn outside_envelope<R: Real>(off: Real3<R>, disp: Real3<R>, radius: R) -> Option<(Real3<R>, Real3<R>, R)> {
    let len_sq = dot(disp, disp);
    let nearest = if len_sq > R::ZERO { scale(disp, ratio(dot(off, disp), len_sq)) } else { [R::ZERO; 3] };
    let away = sub(off, nearest);
    let away_sq = dot(away, away);
    (away_sq > radius * radius).then_some((nearest, away, away_sq))
}

/// See `grain_envelope::keep_in_envelope`.
#[inline(always)]
fn keep_in_envelope<R: Real>(off: Real3<R>, disp: Real3<R>, radius: R) -> Real3<R> {
    match outside_envelope(off, disp, radius) {
        None => off,
        // away_sq is above radius^2, so above zero.
        Some((nearest, away, away_sq)) => add(nearest, scale(away, radius / away_sq.root())),
    }
}

/// See `wall_clamp::clamp_to_walls`. The wall limits are subtracted as whole
/// numbers and cut to twice the farthest push before they become floats, so
/// they are exact however far away the walls are.
#[inline]
fn clamp_to_walls<R: Real>(origin: [i32; 3], off: Real3<R>, disp: Real3<R>, walls: &BoxWalls, envelope: R) -> Real3<R> {
    let far = FARTHEST_PUSH / ONE; // in units
    let limits = [0, 1, 2].map(|a| {
        let limit = |wall: i32| i64::from(wall) - i64::from(origin[a]);
        let low = limit(walls.min[a]).clamp(-2 * far, far);
        let high = limit(walls.max[a]).clamp(-far, 2 * far);
        (R::from_i64(low * ONE), R::from_i64(high * ONE))
    });
    let inside = |off: Real3<R>| {
        [0, 1, 2].map(|a| {
            let (low, high) = limits[a];
            if off[a] < low {
                low
            } else if off[a] > high {
                high
            } else {
                off[a]
            }
        })
    };
    let clamped = inside(off);
    if clamped == off || outside_envelope(clamped, disp, envelope).is_none() {
        return clamped;
    }
    let mut first_hit = R::ONE;
    for a in 0..3 {
        if clamped[a] != off[a] && off[a] != R::ZERO {
            // Same sign or zero over a larger size: a share of the way.
            let hit = ratio(if off[a] < R::ZERO { -clamped[a] } else { clamped[a] }, if off[a] < R::ZERO { -off[a] } else { off[a] });
            if hit < first_hit {
                first_hit = hit;
            }
        }
    }
    inside(scale(off, first_hit))
}

/// See `region_solve::velocity_from_motion`.
#[inline]
fn velocity_from_motion<R: Real>(moved: Real3<R>, swept: Real3<R>) -> Real3<R> {
    [0, 1, 2].map(|a| {
        let (m, s) = (moved[a], swept[a]);
        if m > R::ZERO && s > R::ZERO {
            if m < s { m } else { s }
        } else if m < R::ZERO && s < R::ZERO {
            if m > s { m } else { s }
        } else {
            R::ZERO
        }
    })
}

struct Sweep<'a, R> {
    buffer: &'a RegionBuffer,
    work: &'a mut FloatWork<R>,
    model: Model<R>,
    walls: &'a BoxWalls,
}

impl<R: Real> Sweep<'_, R> {
    #[inline(always)]
    fn neighbour(&self, i: usize, j: usize) -> Neighbour<R> {
        let b = self.buffer;
        let (a, o) = (b.start[i], b.start[j]);
        // Neighbours are closer than 2^24 units: the difference is exact in
        // `i32` and in either float type.
        let rel = [0, 1, 2].map(|k| R::from_i32(a[k].wrapping_sub(o[k])) * R::from_i64(ONE));
        Neighbour {
            rel_start: rel,
            shift: self.work.shift[j],
            off: self.work.off[j],
            fixed: b.asleep[j],
            halo: j >= b.own,
            airborne: b.airborne[i] && b.airborne[j],
            faster: (b.speed[j], b.rows[j]) > (b.speed[i], b.rows[i]),
            rows: (b.rows[i], b.rows[j]),
        }
    }

    #[inline(always)]
    fn list(&self, i: usize) -> std::ops::Range<usize> {
        self.buffer.nbr_start[i] as usize..self.buffer.nbr_start[i + 1] as usize
    }

    #[inline(always)]
    fn mover(&self, i: usize) -> Mover<R> {
        Mover { shift: self.work.shift[i], off: self.work.off[i], touched: false }
    }

    fn separate(&mut self, i: usize) {
        let mut mover = self.mover(i);
        for n in self.list(i) {
            let nb = self.neighbour(i, self.buffer.nbrs[n] as usize);
            separate_starts(&mut mover, &nb, &self.model);
        }
        let zero = [R::ZERO; 3];
        let shift = keep_in_envelope(mover.shift, zero, self.model.envelope);
        let shift = clamp_to_walls(self.buffer.start[i], shift, zero, self.walls, self.model.envelope);
        self.work.shift[i] = self.model.tidy(shift);
    }

    /// Returns whether a swept contact was active.
    fn relax(&mut self, i: usize, backward: bool, last: bool) -> bool {
        let mut mover = self.mover(i);
        let range = self.list(i);
        if backward {
            for n in range.rev() {
                let nb = self.neighbour(i, self.buffer.nbrs[n] as usize);
                respond(&mut mover, &nb, &self.model, last);
            }
        } else {
            for n in range {
                let nb = self.neighbour(i, self.buffer.nbrs[n] as usize);
                respond(&mut mover, &nb, &self.model, last);
            }
        }
        let shift = self.work.shift[i];
        let wanted = add(shift, mover.off);
        let kept = keep_in_envelope(wanted, self.work.disp[i], self.model.envelope);
        let end = clamp_to_walls(self.buffer.start[i], kept, self.work.disp[i], self.walls, self.model.envelope);
        self.work.off[i] = self.model.tidy(sub(end, shift));
        if last {
            self.work.held_back[i] = self.model.tidy(sub(wanted, kept));
        }
        mover.touched
    }
}

/// What the sweeps left, for tests: every stored float is finite and not
/// subnormal.
fn all_plain<R: Real>(work: &FloatWork<R>) -> bool {
    let plain = |v: &Vec<Real3<R>>| v.iter().flatten().all(|c| c.is_plain());
    plain(&work.shift) && plain(&work.off) && plain(&work.held_back)
}

/// `RegionBuffer::solve` with floats inside. Reads and writes the same
/// fields of the buffer.
pub(crate) fn solve<R: Real>(buffer: &mut RegionBuffer, work: &mut FloatWork<R>, params: &SphereParams, iterations: usize) {
    let (own, all) = (buffer.own, buffer.start.len());
    work.shift.clear();
    work.shift.extend(buffer.shift.iter().map(|&v| real3::<R>(v)));
    work.off.clear();
    work.off.extend(buffer.off.iter().map(|&v| real3::<R>(v)));
    work.disp.clear();
    work.disp.extend(buffer.disp[..own].iter().map(|&v| real3::<R>(v)));
    work.held_back.clear();
    work.held_back.resize(own, [R::ZERO; 3]);
    debug_assert_eq!(work.shift.len(), all);

    let mut touched = std::mem::take(&mut buffer.touched);
    let mut grain_solves = 0u64;
    {
        let mut sweep = Sweep { buffer, work, model: Model::new(params), walls: &params.walls };
        for pass in 0..START_SWEEPS {
            for k in 0..own {
                let i = if pass % 2 == 1 { own - 1 - k } else { k };
                if !sweep.list(i).is_empty() {
                    sweep.separate(i);
                }
            }
        }
        for i in 0..own {
            if sweep.list(i).is_empty() && !sweep.buffer.asleep[i] {
                grain_solves += 1;
                touched[i] = sweep.relax(i, false, true);
            }
        }
        for pass in 0..iterations {
            let backward = (iterations - 1 - pass) % 2 == 1;
            let last = pass + 1 == iterations;
            for k in 0..own {
                let i = if backward { own - 1 - k } else { k };
                if !sweep.list(i).is_empty() {
                    grain_solves += 1;
                    let hit = sweep.relax(i, backward, last);
                    if last {
                        touched[i] = hit;
                    }
                }
            }
        }
    }
    debug_assert!(all_plain(work), "a float left the plain range");

    // Back to whole numbers: the one place floats are rounded.
    let to_fixed = |v: Real3<R>| -> Fixed3 { [nearest(v[0]), nearest(v[1]), nearest(v[2])] };
    let slowed: R = share_of(params.linear_damping.share());
    for i in 0..own {
        let damping = if touched[i] && !buffer.airborne[i] { slowed } else { R::ONE };
        let (shift, off) = (work.shift[i], work.off[i]);
        let moved = velocity_from_motion(add(shift, off), off);
        buffer.vel[i] = to_fixed(scale(add(moved, work.held_back[i]), damping));
        buffer.shift[i] = to_fixed(shift);
        buffer.off[i] = to_fixed(off);
        buffer.held_back[i] = to_fixed(work.held_back[i]);
    }
    buffer.touched = touched;
    buffer.grain_solves += grain_solves;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model<R: Real>() -> Model<R> {
        let reach = R::from_i64(2000 * ONE);
        Model {
            reach,
            reach_sq: reach * reach,
            friction: R::HALF,
            up: [R::ZERO, R::ONE, R::ZERO],
            resting_sq: R::from_i64(200 * ONE * 200 * ONE),
            envelope: R::from_i64(100 * ONE),
            smallest: R::ONE / R::from_i64(1 << SMALLEST_BITS),
            farthest: R::from_i64(FARTHEST_PUSH),
        }
    }

    fn neighbour<R: Real>(rel: [i64; 3]) -> Neighbour<R> {
        Neighbour { rel_start: real3(rel), shift: [R::ZERO; 3], off: [R::ZERO; 3], fixed: true, halo: false, airborne: false, faster: false, rows: (1, 2) }
    }

    fn lands_on_the_surface<R: Real + std::fmt::Debug>() {
        let m = model::<R>();
        // Falling straight onto a fixed grain two and a half diameters below.
        let mut mover = Mover { shift: [R::ZERO; 3], off: real3([0, -4000 * ONE, 0]), touched: false };
        respond(&mut mover, &neighbour([0, 5000 * ONE, 0]), &m, false);
        assert!(mover.touched);
        assert_eq!(mover.off.map(nearest), [0, -3000 * ONE, 0]);
        // Moving away: nothing.
        let mut mover = Mover { shift: [R::ZERO; 3], off: real3([0, 4000 * ONE, 0]), touched: false };
        respond(&mut mover, &neighbour([0, 5000 * ONE, 0]), &m, false);
        assert!(!mover.touched);
    }

    #[test]
    fn a_falling_grain_stops_on_the_one_below() {
        lands_on_the_surface::<f32>();
        lands_on_the_surface::<f64>();
    }

    fn coincident_centres_use_the_fallback<R: Real + std::fmt::Debug>() {
        let m = model::<R>();
        let mut mover = Mover { shift: [R::ZERO; 3], off: [R::ZERO; 3], touched: false };
        separate_starts(&mut mover, &neighbour([0; 3]), &m);
        let moved = dot(mover.shift, mover.shift).root();
        assert!(mover.shift.iter().all(|c| c.is_plain()));
        assert!((nearest(moved) - 2000 * ONE).abs() <= 1, "{moved:?}");
    }

    #[test]
    fn two_grains_in_one_place_part_without_a_division_by_zero() {
        coincident_centres_use_the_fallback::<f32>();
        coincident_centres_use_the_fallback::<f64>();
    }

    #[test]
    fn tidy_keeps_components_at_zero_or_in_range() {
        let m = model::<f32>();
        let tidied = m.tidy([1e-30, -3e9, 5.0]);
        assert_eq!(tidied, [0.0, -(FARTHEST_PUSH as f32), 5.0]);
        assert_eq!(m.tidy([f32::MIN_POSITIVE / 4.0, -1e-8, 0.0]), [0.0; 3]);
    }

    /// Wall limits are exact however far the walls are (an `i32` apart).
    #[test]
    fn a_far_wall_does_nothing_and_a_near_one_is_exact() {
        let walls = BoxWalls { min: [i32::MIN, -5, i32::MIN], max: [i32::MAX, i32::MAX, i32::MAX] };
        let off: Real3<f32> = real3([70_000 * ONE, -900 * ONE, -70_000 * ONE]);
        let end = clamp_to_walls([2_000_000_000, 100, -2_000_000_000], off, off, &walls, 1e9);
        assert_eq!(end.map(nearest), [70_000 * ONE, -105 * ONE, -70_000 * ONE]);
    }
}
