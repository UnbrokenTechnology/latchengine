//! Gauss-Seidel sweeps over a region's owned grains.

use super::grain_envelope::keep_in_envelope;
use super::region_buffer::RegionBuffer;
use super::sphere_kernel::{respond, separate_starts, ContactModel, Mover, Neighbour};
use super::vec3::{add, offset, sub};
use super::wall_clamp::clamp_to_walls;
use super::SphereParams;

/// Sweeps that move start points out of overlaps before the swept solve.
const START_SWEEPS: usize = 2;

/// Velocity from a tick's motion, per axis: the smaller of the actual
/// displacement (`moved`, from the stored start) and the displacement from
/// the shifted start (`swept`), or zero if they disagree in sign. So moving
/// a grain out of an overlap never gives it velocity (no popping), and a
/// grain lifted out of an overlap and falling back onto it the same tick
/// does not keep the fall as velocity while it stays put.
fn velocity_from_motion(moved: [f32; 3], swept: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|a| {
        let (m, s) = (moved[a], swept[a]);
        if m * s <= 0.0 { 0.0 } else if m.abs() < s.abs() { m } else { s }
    })
}

/// Relative displacement per tick (as a multiple of gravity's) below which
/// a contact, or a halo grain, is resting.
pub(crate) const RESTING_GRAVITY_STEPS: f32 = 4.0;

fn contact_model(params: &SphereParams) -> ContactModel {
    let g = params.gravity.map(f32::from);
    let g_len = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
    let up = if g_len > 0.0 { g.map(|v| -v / g_len) } else { [0.0; 3] };
    let resting = RESTING_GRAVITY_STEPS * g_len;
    ContactModel { reach: params.diameter as f32, friction: params.tangent_friction, up, resting_sq: resting * resting }
}

impl RegionBuffer {
    /// Position-based solve (Macklin et al. 2014, "Unified Particle
    /// Physics"): first a few sweeps move overlapping start points apart
    /// (no velocity gained), then `iterations` sweeps resolve the swept
    /// contacts on end points. Each grain moves only itself, then is kept in
    /// its envelope and inside the walls. Velocity comes from the motion (see
    /// `velocity_from_motion`), plus any momentum the envelope held back;
    /// friction acts in the last sweep; grains that touched are damped.
    /// Halo grains keep their predicted paths.
    ///
    /// Sweeps alternate direction (symmetric Gauss-Seidel; the last one runs
    /// forward, bottom-up) and neighbour lists are in hashed order, so no
    /// sideways direction is favoured.
    pub fn solve(&mut self, params: &SphereParams, iterations: usize) {
        let model = contact_model(params);
        let envelope = params.contact_margin as f32 * 0.5;
        for sweep in 0..START_SWEEPS {
            for k in 0..self.own {
                let i = if sweep % 2 == 1 { self.own - 1 - k } else { k };
                if !self.list(i).is_empty() {
                    self.separate(i, &model, params, envelope);
                }
            }
        }
        // Grains with no contact only move and meet the walls: once is enough.
        for i in 0..self.own {
            if self.list(i).is_empty() && !self.asleep[i] {
                self.relax(i, &model, params, envelope, false, true);
            }
        }
        for sweep in 0..iterations {
            // Alternate, ending forward: grains are sorted bottom-up inside
            // each block, so the last sweep places every grain on the final
            // position of what it rests on.
            let backward = (iterations - 1 - sweep) % 2 == 1;
            let last = sweep + 1 == iterations;
            for k in 0..self.own {
                let i = if backward { self.own - 1 - k } else { k };
                if !self.list(i).is_empty() {
                    self.relax(i, &model, params, envelope, backward, last);
                }
            }
        }
        for i in 0..self.own {
            let damping = if self.touched[i] { params.linear_damping } else { 1.0 };
            let moved = velocity_from_motion(add(self.shift[i], self.off[i]), self.off[i]);
            let vel = add(moved, self.held_back[i]);
            let with = self.carrier[i];
            self.vel[i] = if with == [0.0; 3] {
                vel.map(|v| v * damping)
            } else {
                // Lying on a moving cluster: only motion relative to it is damped.
                add(with, sub(vel, with).map(|v| v * damping))
            };
        }
    }

    fn neighbour(&self, i: usize, j: usize) -> Neighbour {
        Neighbour {
            rel_start: offset(self.start[i], self.start[j]),
            shift: self.shift[j],
            off: self.off[j],
            fixed: self.asleep[j],
            halo: j >= self.own,
            faster: (self.speed[j], self.rows[j]) > (self.speed[i], self.rows[i]),
            rows: (self.rows[i], self.rows[j]),
        }
    }

    fn list(&self, i: usize) -> std::ops::Range<usize> {
        self.nbr_start[i] as usize..self.nbr_start[i + 1] as usize
    }

    fn separate(&mut self, i: usize, model: &ContactModel, params: &SphereParams, envelope: f32) {
        let mut mover = self.mover(i);
        for n in self.list(i) {
            let nb = self.neighbour(i, self.nbrs[n] as usize);
            separate_starts(&mut mover, &nb, model);
        }
        // The shift stays in the envelope and the walls, like an end point.
        let shift = keep_in_envelope(mover.shift, [0.0; 3], envelope);
        self.shift[i] = clamp_to_walls(self.start[i], shift, [0.0; 3], &params.walls, envelope);
    }

    fn relax(&mut self, i: usize, model: &ContactModel, params: &SphereParams, envelope: f32, backward: bool, last: bool) {
        self.grain_solves += 1;
        let mut mover = self.mover(i);
        let range = self.list(i);
        let mut visit = |n: usize| {
            let nb = self.neighbour(i, self.nbrs[n] as usize);
            respond(&mut mover, &nb, model, last);
        };
        if backward {
            range.rev().for_each(&mut visit);
        } else {
            range.for_each(&mut visit);
        }
        // Envelope and walls act on the end point (shift + off) from the stored start.
        let shift = self.shift[i];
        let wanted = add(shift, mover.off);
        let kept = keep_in_envelope(wanted, self.disp[i], envelope);
        let end = clamp_to_walls(self.start[i], kept, self.disp[i], &params.walls, envelope);
        self.off[i] = sub(end, shift);
        if last {
            self.touched[i] = mover.touched;
            self.carrier[i] = mover.carrier;
            self.held_back[i] = sub(wanted, kept);
        }
    }

    fn mover(&self, i: usize) -> Mover {
        Mover { shift: self.shift[i], off: self.off[i], touched: false, carrier: [0.0; 3], worst_push: 0.0 }
    }
}
