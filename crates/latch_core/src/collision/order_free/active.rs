//! Which bodies a tick has to look at when most of the world sleeps.
//!
//! A body that is still (asleep, or immovable and not moving) changes only
//! if something reaches it: a strike, a neighbor that moved away or presses
//! too hard, or a support wave. All of these travel along relations, one
//! neighbor at a time. So the tick solves the *active set*: every body that
//! is not still, and the still ones within a number of neighbor steps of
//! them. Everything else is written back as it is.
//!
//! The result is the one the solve of all bodies gives, bit for bit. Why:
//!
//! * The set is closed where it matters. A body with steps left has all its
//!   neighbors in the set; only the bodies of the outermost layer (no steps
//!   left) have neighbors outside, and they are still.
//! * A sleeping body that is not struck skips every neighbor that is still
//!   and was not struck in this tick either (`solver::relax`). A struck
//!   sleeper does act on the next one, so a strike can run on through
//!   sleepers, one step a pass. To reach a body outside the set it has to
//!   strike one of the outermost layer first, and a struck body stays
//!   struck to the end of the tick. So the missing neighbors make no
//!   difference *as long as no body of the outermost layer is struck*.
//!   [`Active::widen`] checks exactly that after the solve and, if it does
//!   not hold, grows the set and the tick is solved again.
//! * What cannot be checked afterwards is given enough steps beforehand:
//!   the impact estimate (`impact_reach + 1` from everything that moves, if
//!   it can run at all: all its searches start at awake bodies and go
//!   `impact_reach` steps), the support wave (`iterations` from everything
//!   that moves, if any body starts one), and a still immovable body between an
//!   awake body and a sleeper (two steps from every awake body).
//! * A sleeper pressed into a still immovable body beyond the rest allowance
//!   is woken by `wake::find_woken` though nothing moves; such sleepers are
//!   put in the set.
//!
//! Neighbors are found here with a wider test than the pair search uses
//! (`near`), so the set can only be larger than needed, never smaller.

use super::body::Body;
use super::light_body::is_light_for;
use super::memory::filled;
use super::solver::most_at_rest;
use super::wake::overlap;
use crate::collision::parts::Parts;
use crate::collision::{ResolverConfig, SphereParams};

/// Steps an awake body passes on: its neighbors are solved against all of
/// theirs, which are the obstacles of the outermost layer. A sleeper struck
/// by an awake body is then inside the set; only if it strikes the next
/// sleeper in the same tick does the check of [`Active::widen`] fail.
const AWAKE: usize = 2;

/// With more passes or impact reach than this, all bodies are solved.
const MOST_STEPS: usize = 1_024;

/// Below this many frontier bodies a layer is walked on one thread.
const PARALLEL_FROM: usize = 256;

/// What decides whether the active set is used, and how wide it starts.
/// None of it can change a result.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tuning {
    /// Use the set only if at least one body in this many is still.
    pub worth: usize,
    /// Steps an awake body passes on in a world without still immovable
    /// bodies: [`AWAKE`], or 1 to solve fewer bodies and solve again with
    /// more whenever a sleeper is struck (so far only tests do that, to
    /// exercise the check).
    pub awake: usize,
    /// After this many failed checks all bodies are solved.
    pub rounds: u32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { worth: 8, awake: AWAKE, rounds: 3 }
    }
}

/// What the active set works in, kept from tick to tick.
#[derive(Default)]
pub(crate) struct ActiveMemory {
    grid: Grid,
    /// 0: left out. Otherwise one more than the steps the body passes on.
    steps: Vec<u16>,
    /// Bodies whose `steps` rose to the index and were not passed on yet.
    queue: Vec<Vec<u32>>,
    found: Vec<u32>,
    parts: Parts<u32>,
}

#[cfg(test)]
impl ActiveMemory {
    /// Fill it with what no tick would leave.
    pub fn scribble(&mut self) {
        let Self { grid, steps, queue, found, parts: _ } = self;
        *grid = Grid { min: [7; 3], cell: 3, cells: [9; 3], usual: 1 << 40, drift: 1 << 40, starts: vec![5; 9], entries: vec![6; 9], next: vec![8; 9] };
        steps.fill(9);
        queue.resize_with(5, Vec::new);
        queue.iter_mut().for_each(|q| *q = vec![1, 0]);
        *found = vec![1; 4];
    }
}

/// The active set of one tick.
pub(crate) struct Active<'a> {
    bodies: &'a [Body],
    margin: i64,
    memory: &'a mut ActiveMemory,
    /// Steps a struck body of the outermost layer gets.
    wider: usize,
    tuning: Tuning,
    /// Failed checks so far.
    pub rounds: u32,
    all: bool,
}

impl<'a> Active<'a> {
    /// The active set of `bodies` (after their links were built), or `None`
    /// if too few are still for it to pay: solve all of them then. Not to
    /// be called for a world in which nothing moves.
    pub fn choose(bodies: &'a [Body], params: &SphereParams, config: &ResolverConfig, tuning: Tuning, memory: &'a mut ActiveMemory) -> Option<Self> {
        let (passes, reach) = (config.iterations, config.impact_reach);
        let still = bodies.iter().filter(|b| b.is_still()).count();
        if still == 0 || still.saturating_mul(tuning.worth) < bodies.len() || passes.max(reach) > MOST_STEPS {
            return None;
        }
        let margin = i64::from(params.contact_margin.max(0));
        let wake_sq = u64::from(params.sleep.wake_speed.unsigned_abs()).pow(2);
        // Wider than `impact::strikes`.
        let fast = |b: &Body| {
            let sq: u64 = b.disp.iter().map(|&d| u64::from(d.unsigned_abs()).pow(2)).sum();
            !b.is_still() && sq + sq / 1_024 + 1 >= wake_sq
        };
        let movable = || bodies.iter().filter(|b| !b.immovable);
        let lightest = movable().min_by(|a, b| a.mass.total_cmp(&b.mass));
        let heaviest = movable().max_by(|a, b| a.mass.total_cmp(&b.mass));
        let unequal = matches!((lightest, heaviest), (Some(l), Some(h)) if is_light_for(l, h));
        // Steps every body that is not still passes on: a path to a sleeper
        // may lead through awake bodies, which are not in the grid.
        let fixed = bodies.iter().any(|b| b.immovable && b.is_still());
        let mut base = if fixed { AWAKE } else { tuning.awake.clamp(1, AWAKE) };
        if reach > 0 && unequal && movable().any(fast) {
            base = base.max(reach + 1);
        }
        if bodies.iter().any(|b| b.wakes_above) {
            base = base.max(passes);
        }
        memory.grid.fill(bodies, margin);
        filled(&mut memory.steps, bodies.len(), 0);
        memory.queue.iter_mut().for_each(Vec::clear);
        let mut active = Self {
            bodies,
            margin,
            memory,
            wider: passes.max(1),
            tuning,
            rounds: 0,
            all: false,
        };
        for (i, body) in bodies.iter().enumerate() {
            if !body.is_still() {
                active.raise(i as u32, base);
            } else if body.linked {
                // Links may move a sleeping group a little; its neighbors
                // have to be there to be woken by that.
                active.raise(i as u32, 1);
            }
        }
        if params.sleep.ticks > 0 {
            let ActiveMemory { grid, found, parts, .. } = &mut *active.memory;
            let pressed = |i: usize, found: &mut Vec<u32>| {
                let still = &bodies[i];
                if still.immovable && still.is_still() {
                    grid.near(bodies, i as u32, margin, |j| {
                        let sleeper = &bodies[j as usize];
                        if sleeper.asleep && overlap(still, sleeper) > most_at_rest(still, sleeper, params) {
                            found.push(j);
                        }
                    });
                }
            };
            found.clear();
            parts.gather(bodies.len(), PARALLEL_FROM, true, found, |range, found| range.for_each(|i| pressed(i, found)));
            active.raise_found(1);
        }
        active.spread();
        Some(active)
    }

    /// Let body `i` pass on at least `steps` steps.
    fn raise(&mut self, i: u32, steps: usize) {
        let level = steps + 1;
        let ActiveMemory { steps, queue, .. } = &mut *self.memory;
        if usize::from(steps[i as usize]) < level {
            steps[i as usize] = level as u16;
            if queue.len() <= level {
                queue.resize_with(level + 1, Vec::new);
            }
            queue[level].push(i);
        }
    }

    /// [`raise`](Self::raise) every body in `memory.found`.
    fn raise_found(&mut self, steps: usize) {
        for k in 0..self.memory.found.len() {
            self.raise(self.memory.found[k], steps);
        }
    }

    /// Walk outward, most steps first, so every body is passed on once with
    /// the most steps it ever gets.
    fn spread(&mut self) {
        let (bodies, margin) = (self.bodies, self.margin);
        for level in (2..self.memory.queue.len()).rev() {
            let ActiveMemory { grid, steps, queue, found, parts } = &mut *self.memory;
            let front = &mut queue[level];
            let around = |&i: &u32, found: &mut Vec<u32>| {
                if usize::from(steps[i as usize]) == level {
                    grid.near(bodies, i, margin, |j| {
                        if usize::from(steps[j as usize]) < level - 1 {
                            found.push(j);
                        }
                    });
                }
            };
            found.clear();
            let threads = front.len() >= PARALLEL_FROM;
            parts.gather(front.len(), PARALLEL_FROM / 4, threads, found, |range, found| front[range].iter().for_each(|i| around(i, found)));
            front.clear();
            self.raise_found(level - 2);
        }
    }

    /// Leave the bodies of the set in `members`, in rising order.
    pub fn members(&self, members: &mut Vec<u32>) {
        let all = self.all;
        members.clear();
        members.extend(self.memory.steps.iter().enumerate().filter(|&(_, &s)| all || s > 0).map(|(i, _)| i as u32));
    }

    /// The check after a solve of `members`: `struck(k)` says whether member
    /// `k` was struck in it. True if the set had to grow: the solve is not
    /// the full one's then, and has to be done again with the new members.
    pub fn widen(&mut self, members: &[u32], struck: impl Fn(usize) -> bool) -> bool {
        if self.all {
            return false;
        }
        let ActiveMemory { steps, found, .. } = &mut *self.memory;
        found.clear();
        found.extend(members.iter().enumerate().filter(|&(k, &i)| steps[i as usize] == 1 && struck(k)).map(|(_, &i)| i));
        if found.is_empty() {
            return false;
        }
        self.rounds += 1;
        if self.rounds >= self.tuning.rounds {
            self.all = true;
            return true;
        }
        self.raise_found(self.wider);
        self.spread();
        true
    }
}

/// The paths of `q` and the still body `s` may come within contact
/// distance: the pair search's test (`relations::paths_come_close`) with
/// room for its rounding, so this holds whenever that does. In whole
/// numbers: the distance of `s` from the path of `q`, with the little a
/// still body may move (a linked sleeper) added to the room.
fn near(q: &Body, s: &Body, margin: i64) -> bool {
    let to = [0, 1, 2].map(|a| i64::from(s.motion.pos[a]) - i64::from(q.motion.pos[a]));
    let path = q.disp.map(i64::from);
    let reach = (i64::from(q.diameter) + i64::from(s.diameter) + 1) / 2 + margin;
    let limit = reach + reach / 1_024 + 3 + drift(s);
    if (0..3).any(|a| to[a] < path[a].min(0) - limit || to[a] > path[a].max(0) + limit) {
        return false;
    }
    let dot = |a: [i64; 3], b: [i64; 3]| (0..3).map(|k| i128::from(a[k]) * i128::from(b[k])).sum::<i128>();
    let limit_sq = i128::from(limit) * i128::from(limit);
    let (along, length) = (dot(to, path), dot(path, path));
    if along <= 0 {
        return dot(to, to) <= limit_sq;
    }
    if along >= length {
        let rest = [0, 1, 2].map(|a| to[a] - path[a]);
        return dot(rest, rest) <= limit_sq;
    }
    // Beside the path: distance² = |to|² - along² / length. Numbers too
    // large to multiply count as near.
    match ((dot(to, to) - limit_sq).checked_mul(length), along.checked_mul(along)) {
        (Some(left), Some(right)) => left <= right,
        _ => true,
    }
}

/// How far a still body may be from where it began: nothing, but for a
/// sleeper that its links pull.
fn drift(still: &Body) -> i64 {
    still.disp.iter().map(|&d| i64::from(d).abs()).sum()
}

/// Half a diameter with the room `near` adds, rounded up.
fn half(diameter: i64) -> i64 {
    diameter / 2 + diameter / 2_048 + 2
}

/// The still bodies by cell. A body up to the usual size is entered in the
/// cell of its center, a bigger one in every cell it may be found from.
#[derive(Default)]
struct Grid {
    min: [i64; 3],
    cell: i64,
    cells: [i64; 3],
    /// Largest diameter of the bodies entered by their center.
    usual: i64,
    /// Largest [`drift`] of a body entered.
    drift: i64,
    starts: Vec<u32>,
    entries: Vec<u32>,
    /// Where the next entry of each cell goes, while they are filled in.
    next: Vec<u32>,
}

impl Grid {
    /// Become the grid of the still ones of `bodies`.
    fn fill(&mut self, bodies: &[Body], margin: i64) {
        let still = || bodies.iter().enumerate().filter(|(_, b)| b.is_still());
        let (mut count, mut total) = (0i64, 0i64);
        let (mut min, mut max) = ([i64::MAX; 3], [i64::MIN; 3]);
        for (_, body) in still() {
            count += 1;
            total += i64::from(body.diameter);
            for a in 0..3 {
                min[a] = min[a].min(i64::from(body.motion.pos[a]));
                max[a] = max[a].max(i64::from(body.motion.pos[a]));
            }
        }
        if count == 0 {
            (self.min, self.cell, self.cells, self.usual, self.drift) = ([0; 3], 1, [1; 3], 0, 0);
            filled(&mut self.starts, 2, 0);
            self.entries.clear();
            return;
        }
        let usual = (total + count - 1) / count;
        let mut cell = usual + margin + usual / 1_024 + 8;
        let cells_at = |cell: i64| [0, 1, 2].map(|a| (max[a] - min[a]) / cell + 1);
        let most = 4 * count as i128 + 4_096;
        while cells_at(cell).iter().map(|&c| c as i128).product::<i128>() > most {
            cell *= 2;
        }
        (self.min, self.cell, self.cells, self.usual, self.drift) = (min, cell, cells_at(cell), 0, 0);
        let total_cells = self.cells.iter().product::<i64>() as usize;
        // Taken out while `cells_of` reads the rest.
        let (mut starts, mut entries, mut next) = (std::mem::take(&mut self.starts), std::mem::take(&mut self.entries), std::mem::take(&mut self.next));
        filled(&mut starts, total_cells + 1, 0);
        for (_, body) in still() {
            self.cells_of(body, usual, |c| starts[c + 1] += 1);
            if i64::from(body.diameter) <= usual {
                self.usual = self.usual.max(i64::from(body.diameter));
            }
            self.drift = self.drift.max(drift(body));
        }
        for c in 0..total_cells {
            starts[c + 1] += starts[c];
        }
        next.clone_from(&starts);
        filled(&mut entries, starts[total_cells] as usize, 0);
        for (i, body) in still() {
            self.cells_of(body, usual, |c| {
                entries[next[c] as usize] = i as u32;
                next[c] += 1;
            });
        }
        (self.starts, self.entries, self.next) = (starts, entries, next);
    }

    /// Cell index along axis `a` of coordinate `at`; outside, the nearest.
    fn index(&self, a: usize, at: i64) -> i64 {
        ((at - self.min[a]).div_euclid(self.cell)).clamp(0, self.cells[a] - 1)
    }

    /// Call `f` with every cell from `lo` to `hi`.
    fn each_cell(&self, lo: [i64; 3], hi: [i64; 3], mut f: impl FnMut(usize)) {
        let (lo, hi) = ([0, 1, 2].map(|a| self.index(a, lo[a])), [0, 1, 2].map(|a| self.index(a, hi[a])));
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let row = (y * self.cells[2] + z) * self.cells[0];
                for x in lo[0]..=hi[0] {
                    f((row + x) as usize);
                }
            }
        }
    }

    /// The cells a still body is entered in.
    fn cells_of(&self, body: &Body, usual: i64, f: impl FnMut(usize)) {
        let at = body.motion.pos.map(i64::from);
        let around = if i64::from(body.diameter) <= usual { 0 } else { half(i64::from(body.diameter)) };
        self.each_cell(at.map(|v| v - around), at.map(|v| v + around), f);
    }

    /// Call `f` with every still body near body `i` (see [`near`]), some of
    /// them more than once.
    fn near(&self, bodies: &[Body], i: u32, margin: i64, mut f: impl FnMut(u32)) {
        let body = &bodies[i as usize];
        let around = half(i64::from(body.diameter)) + half(self.usual) + margin + margin / 1_024 + 4 + self.drift;
        let end = |a: usize| i64::from(body.motion.pos[a]) + i64::from(body.disp[a]);
        let lo = [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).min(end(a)) - around);
        let hi = [0, 1, 2].map(|a| i64::from(body.motion.pos[a]).max(end(a)) + around);
        self.each_cell(lo, hi, |c| {
            for &j in &self.entries[self.starts[c] as usize..self.starts[c + 1] as usize] {
                if j != i && near(body, &bodies[j as usize], margin) {
                    f(j);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::order_free::link_groups::LinkGroups;
    use crate::collision::order_free::relations::Relations;
    use crate::collision::{BoxWalls, GrainMotion, SleepParams, SphereBody};

    fn next(state: &mut u64, bound: usize) -> usize {
        *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((*state >> 33) % bound as u64) as usize
    }

    /// Every pair the pair search relates, of which one body is still, is
    /// found by the grid from the other one, whatever the sizes.
    #[test]
    fn the_grid_finds_every_related_still_body() {
        let params = SphereParams {
            diameter: 2_000,
            walls: BoxWalls::OPEN,
            gravity: [0, -50, 0],
            contact_margin: 500,
            linear_damping: crate::Fraction::new(0.9),
            tangent_friction: crate::Fraction::new(0.2),
            sleep: SleepParams::for_diameter(2_000),
        };
        let mut seed = 11;
        let (mut pairs, mut grid) = (0, Grid::default());
        for round in 0..20 {
            let spread = [20_000, 60_000, 400_000][round % 3];
            let bodies: Vec<Body> = (0..600u64)
                .map(|key| {
                    let pos = [0; 3].map(|_| (next(&mut seed, spread) as i64 - spread as i64 / 2) as i32);
                    let moves = next(&mut seed, 4) == 0;
                    let vel = [0; 3].map(|_| if moves { next(&mut seed, 3_000) as i16 - 1_500 } else { 0 });
                    let diameter = [1_000, 2_000, 2_000, 2_000, 3_000, 9_000, 30_000][next(&mut seed, 7)];
                    let mass = if next(&mut seed, 9) == 0 { SphereBody::IMMOVABLE } else { 1 + next(&mut seed, 50) as u32 };
                    let rest = if moves { 0 } else { params.sleep.ticks };
                    Body::new(key, GrainMotion { pos, vel, rest, ..GrainMotion::default() }, SphereBody { diameter, mass }, false, &params)
                })
                .collect();
            let relations = Relations::of_bodies(&bodies, &LinkGroups::default(), 500);
            grid.fill(&bodies, 500);
            for i in 0..bodies.len() {
                let mut found = Vec::new();
                grid.near(&bodies, i as u32, 500, |j| found.push(j));
                assert!(found.iter().all(|&j| bodies[j as usize].is_still()));
                for &j in relations.of(i) {
                    if bodies[j as usize].is_still() {
                        pairs += 1;
                        assert!(found.contains(&j), "round {round}: {i} misses {j}");
                    }
                }
            }
        }
        assert!(pairs > 2_000, "only {pairs} pairs");
    }
}
