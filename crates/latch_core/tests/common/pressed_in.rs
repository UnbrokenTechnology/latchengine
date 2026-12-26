//! Watches a mixed pile: how far spheres are pressed into each other, and
//! whether one ever gets through where there is no room for it.

use super::mixed_scene::*;
use super::sand_scene::GRAVITY;

type P3 = [f64; 3];

pub struct Pile {
    pub run: MixedRun,
}

/// What was seen while a pile fell and settled. Overlaps in percent of the
/// smaller sphere of a pair.
#[derive(Clone, Copy, Debug, Default)]
pub struct Watch {
    pub worst: f64,
    /// Ticks at whose end some pair overlapped more than 25%.
    pub ticks_over_25: usize,
    /// Average over all overlapping pairs and all ticks.
    pub mean: f64,
    pub worst_at_end: f64,
    pub mean_at_end: f64,
    pub awake_at_end: usize,
    /// Times the center of a small sphere was inside a bigger one, or it got
    /// from one side to the other between two bigger ones that were closer
    /// to each other than half its diameter, at any moment of a tick.
    pub passed_through: usize,
    /// All that the total energy ever rose, over what it began with.
    pub energy_made: f64,
}

impl Watch {
    /// What holds for any pile that had the time to settle, asleep or not.
    pub fn check(&self, name: &str) {
        assert_eq!(self.passed_through, 0, "{name}: spheres went through others");
        assert!(self.worst < 40.0, "{name}: {:.1}% pressed in", self.worst);
        assert!(self.worst_at_end < 5.0, "{name}: a pair rests {:.1}% pressed in", self.worst_at_end);
        assert!(self.mean_at_end < 0.4 && self.mean < 0.6, "{name}: average {:.2}%, {:.2}% at the end", self.mean, self.mean_at_end);
    }
}

impl Pile {
    pub fn mixed(count: usize, seed: u64, passes: usize) -> Self {
        Self::changed(count, seed, passes, |_| {})
    }

    /// A mixed pile whose spheres were changed (made smaller or lighter).
    pub fn changed(count: usize, seed: u64, passes: usize, change: impl Fn(&mut Ball)) -> Self {
        let mut scene = mixed_pile(count, [-14_000, 0, -14_000], [14_000, 14_000], seed);
        scene.balls.iter_mut().for_each(change);
        Self { run: MixedRun::new(scene, boxed(14_000, 14_000), order_free(passes)) }
    }

    pub fn watch(&mut self, ticks: usize) -> Watch {
        let mut seen = Watch::default();
        let began = self.energy();
        let (mut energy, mut before) = (began, self.places());
        for _ in 0..ticks {
            self.run.tick();
            let after = self.places();
            let close = self.close_pairs(&before, &after);
            let (worst, mean) = self.overlaps(&close, &after);
            seen.worst = seen.worst.max(worst);
            seen.ticks_over_25 += usize::from(worst > 25.0);
            seen.mean += mean / ticks as f64;
            (seen.worst_at_end, seen.mean_at_end) = (worst, mean);
            seen.passed_through += self.passed_through(&close, &before, &after);
            let now = self.energy();
            seen.energy_made += (now - energy).max(0.0) / began;
            (energy, before) = (now, after);
        }
        seen.awake_at_end = self.run.stats.grains - self.run.stats.asleep;
        seen
    }

    fn places(&self) -> Vec<P3> {
        let states = self.run.states();
        self.run.scene.balls.iter().map(|b| states[&b.key].0).map(|p| [p.x, p.y, p.z].map(f64::from)).collect()
    }

    fn diameter(&self, i: usize) -> f64 {
        f64::from(self.run.scene.balls[i].body.diameter)
    }

    /// Pairs that touch at some moment of the tick, the smaller one first.
    fn close_pairs(&self, before: &[P3], after: &[P3]) -> Vec<(usize, usize)> {
        let lo = |i: usize| before[i][0].min(after[i][0]) - self.diameter(i) / 2.0;
        let hi = |i: usize| before[i][0].max(after[i][0]) + self.diameter(i) / 2.0;
        let mut order: Vec<(f64, usize)> = (0..after.len()).map(|i| (lo(i), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut pairs = Vec::new();
        for (k, &(_, i)) in order.iter().enumerate() {
            for &(left, j) in &order[k + 1..] {
                if left > hi(i) {
                    break;
                }
                let touch = (self.diameter(i) + self.diameter(j)) / 2.0;
                if nearest_to_origin(sub(before[i], before[j]), sub(after[i], after[j])) < touch {
                    pairs.push(if self.diameter(i) <= self.diameter(j) { (i, j) } else { (j, i) });
                }
            }
        }
        pairs
    }

    fn overlaps(&self, pairs: &[(usize, usize)], after: &[P3]) -> (f64, f64) {
        let (mut worst, mut total, mut count) = (0.0f64, 0.0, 0);
        for &(i, j) in pairs {
            let overlap = (self.diameter(i) + self.diameter(j)) / 2.0 - length(sub(after[i], after[j]));
            if overlap > 0.0 {
                let percent = 100.0 * overlap / self.diameter(i);
                worst = worst.max(percent);
                total += percent;
                count += 1;
            }
        }
        (worst, total / f64::from(count.max(1)))
    }

    fn passed_through(&self, pairs: &[(usize, usize)], before: &[P3], after: &[P3]) -> usize {
        let mut count = 0;
        let mut bigger: Vec<Vec<usize>> = vec![Vec::new(); after.len()];
        for &(small, big) in pairs {
            bigger[small].push(big);
            let nearest = nearest_to_origin(sub(before[small], before[big]), sub(after[small], after[big]));
            count += usize::from(nearest < self.diameter(big) / 2.0);
        }
        for (small, around) in bigger.iter().enumerate() {
            for (k, &a) in around.iter().enumerate() {
                for &b in &around[k + 1..] {
                    let room = (self.diameter(a) + self.diameter(b) + self.diameter(small)) / 2.0;
                    let narrow = |at: &[P3]| length(sub(at[a], at[b])) < room;
                    if narrow(before) && narrow(after) {
                        let side = |at: &[P3]| beside(at[small], at[a], at[b]);
                        if let (Some(from), Some(to)) = (side(before), side(after)) {
                            count += usize::from(dot(from, to) < 0.0);
                        }
                    }
                }
            }
        }
        count
    }

    /// Motion and height, of all spheres.
    fn energy(&self) -> f64 {
        let states = self.run.states();
        let of = |b: &Ball| {
            let (p, v) = states[&b.key];
            let speed_sq: f64 = [v.x, v.y, v.z].iter().map(|&c| f64::from(c).powi(2)).sum();
            f64::from(b.body.mass) * (0.5 * speed_sq - f64::from(GRAVITY) * f64::from(p.y))
        };
        self.run.scene.balls.iter().map(of).sum()
    }
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: P3) -> f64 {
    dot(a, a).sqrt()
}

/// How near the straight way from `a` to `b` comes to the origin.
fn nearest_to_origin(a: P3, b: P3) -> f64 {
    let way = sub(b, a);
    let t = if dot(way, way) > 0.0 { (-dot(a, way) / dot(way, way)).clamp(0.0, 1.0) } else { 0.0 };
    length([a[0] + t * way[0], a[1] + t * way[1], a[2] + t * way[2]])
}

/// Offset of `p` from the line through `a` and `b`, if it is between them.
fn beside(p: P3, a: P3, b: P3) -> Option<P3> {
    let (along, to) = (sub(b, a), sub(p, a));
    let t = dot(to, along) / dot(along, along);
    (0.0..=1.0).contains(&t).then(|| sub(to, along.map(|c| c * t)))
}
