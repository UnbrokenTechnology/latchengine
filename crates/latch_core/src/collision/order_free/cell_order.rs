//! The order the solver keeps its bodies in: neighbours in space are
//! neighbours in memory.
//!
//! The world's rows are in the order entities came and went, so a body's
//! neighbours can be anywhere. Every pass reads all of them, and past some
//! ten thousand bodies most of a pass is waiting for memory. So the bodies
//! copied out of the world are put in the order of a curve through the cells
//! of a grid (Morton order) and the results go back through the same index.
//! The solver gives the same bits in any order; the world's rows stay.

use super::body::Body;
use crate::collision::counting_sort::counting_sort;
use rayon::prelude::*;

/// Fewer bodies than this fit in the fast caches in any order, and waking
/// the other threads would cost more than the sort.
const WORTH_IT: usize = 1_024;

/// Bits of the curve sorted by at once.
const DIGIT: u32 = 11;

/// From this many bodies on, sorting digit by digit beats comparing.
const MANY: usize = 2_048;

/// Most bits of a cell's index along one axis: three of them fill a `u64`.
const AXIS_BITS: u32 = 21;

/// Put `bodies[..owned]` and `bodies[owned..]` each in cell order. Leaves
/// the new index of every body in `place`. `sorted` is only memory.
pub(crate) fn sort_by_cell(bodies: &mut Vec<Body>, owned: usize, sorted: &mut Vec<Body>, place: &mut Vec<u32>) {
    place.clear();
    if bodies.len() < WORTH_IT {
        place.extend(0..bodies.len() as u32);
        return;
    }
    let mut order = curve_order(&bodies[..owned], 0);
    order.extend(curve_order(&bodies[owned..], owned as u32));
    order.par_iter().map(|&(_, i)| bodies[i as usize]).collect_into_vec(sorted);
    std::mem::swap(bodies, sorted);
    place.resize(order.len(), 0);
    for (new, &(_, old)) in order.iter().enumerate() {
        place[old as usize] = new as u32;
    }
}

/// The bodies' places on the curve and their indices (counted from `first`),
/// sorted. Bodies in one cell stay in the order they came in.
fn curve_order(bodies: &[Body], first: u32) -> Vec<(u64, u32)> {
    if bodies.is_empty() {
        return Vec::new();
    }
    let place = |b: &Body| b.motion.pos.map(i64::from);
    // The corners of the box around them, and the sum of their diameters.
    let (lo, hi, total) = bodies.par_iter().with_min_len(1_024).map(|b| (place(b), place(b), b.diameter as u64)).reduce(
        || ([i64::MAX; 3], [i64::MIN; 3], 0),
        |a, b| ([0, 1, 2].map(|k| a.0[k].min(b.0[k])), [0, 1, 2].map(|k| a.1[k].max(b.1[k])), a.2 + b.2),
    );
    let extent = (0..3).map(|a| hi[a] - lo[a]).max().unwrap_or(0) as u64;
    let cell = (total / bodies.len() as u64).max((extent >> AXIS_BITS) + 1);
    let mut order: Vec<(u64, u32)> = bodies
        .par_iter()
        .with_min_len(1_024)
        .enumerate()
        .map(|(i, b)| {
            let p = place(b);
            let [x, y, z] = [0, 1, 2].map(|a| spread((p[a] - lo[a]) as u64 / cell));
            (x | y << 1 | z << 2, first + i as u32)
        })
        .collect();
    if bodies.len() < MANY {
        order.sort_unstable();
        return order;
    }
    let bits = 3 * (64 - (extent / cell).leading_zeros());
    let mut sorted = Vec::new();
    for shift in (0..bits).step_by(DIGIT as usize) {
        counting_sort(&order, &mut sorted, 1 << DIGIT, |&(at, _)| (at >> shift) as usize & ((1 << DIGIT) - 1));
        std::mem::swap(&mut order, &mut sorted);
    }
    order
}

/// Move the low 21 bits of `v` apart, two free bits after each.
fn spread(mut v: u64) -> u64 {
    v &= (1 << AXIS_BITS) - 1;
    v = (v | v << 32) & 0x001f_0000_0000_ffff;
    v = (v | v << 16) & 0x001f_0000_ff00_00ff;
    v = (v | v << 8) & 0x100f_00f0_0f00_f00f;
    v = (v | v << 4) & 0x10c3_0c30_c30c_30c3;
    (v | v << 2) & 0x1249_2492_4924_9249
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{BoxWalls, GrainMotion, SleepParams, SphereBody, SphereParams};

    #[test]
    fn spread_leaves_two_free_bits_after_each() {
        for bit in 0..AXIS_BITS {
            assert_eq!(spread(1 << bit), 1 << (3 * bit), "bit {bit}");
        }
        assert_eq!(spread(u64::MAX).count_ones(), AXIS_BITS);
    }

    /// Few and many bodies, own ones and copies, with one far away: every
    /// body gets one place, on its side of `owned`, along the curve.
    #[test]
    fn bodies_are_sorted_along_the_curve_and_can_be_found_again() {
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::OFF,
        };
        for (count, owned, stray) in [(0, 0, false), (100, 60, false), (1_500, 1_500, true), (9_000, 6_000, false), (9_000, 6_000, true)] {
            let mut at = 3u64;
            let mut random = |bound: u64| {
                at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (at >> 33) % bound
            };
            let before: Vec<Body> = (0..count)
                .map(|i| {
                    let mut pos = [0; 3].map(|_: i32| random(80_000) as i32 - 40_000);
                    if stray && i == 5 {
                        pos = [i32::MIN, i32::MAX, 0];
                    }
                    let shape = SphereBody { diameter: 2_000, mass: 1 };
                    Body::new(i as u64, GrainMotion { pos, vel: [0; 3], ..GrainMotion::default() }, shape, false, &params)
                })
                .collect();
            let mut after = before.clone();
            let mut place = Vec::new();
            sort_by_cell(&mut after, owned, &mut Vec::new(), &mut place);
            assert_eq!((after.len(), place.len()), (count, count));
            for (old, &new) in place.iter().enumerate() {
                assert_eq!(after[new as usize].key, before[old].key);
                assert_eq!((new as usize) < owned, old < owned);
            }
            for side in [&after[..owned], &after[owned..]] {
                if count >= WORTH_IT {
                    assert!(curve_order(side, 0).iter().map(|&(_, i)| i).eq(0..side.len() as u32), "{count} bodies");
                }
            }
        }
    }
}
