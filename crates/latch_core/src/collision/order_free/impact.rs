//! Simultaneous, inelastic impacts in isolated groups of free spheres.
//!
//! Pair relaxation moves at most a light sphere's share of momentum per
//! pass. A light-light contact between two heavy-light contacts therefore
//! bottlenecks the impulse. Here the touching contacts share an impulse
//! solve at each time of impact, and the bodies move at their new
//! velocities until the next impact or the end of the tick.

use super::body::Body;
use super::light_body::is_light_for;
use super::link_groups::{Joined, LinkGroups};
use super::link_solve::{LinkMatrix, Vec3};
use super::relations::Relations;
use crate::collision::{BoxWalls, GrainMotion, SphereParams};

// Floating-point tolerance for the contact solve, well below writeback precision.
const EPS: f64 = 1e-7;

pub(crate) fn can_solve_impacts(params: &SphereParams, passes: usize) -> bool {
    passes >= 4
        && params.gravity == [0; 3]
        && params.walls == BoxWalls::OPEN
        && params.sleep.ticks == 0
}

pub(crate) fn solve_impacts(
    bodies: &[Body],
    links: &LinkGroups,
    params: &SphereParams,
    passes: usize,
    out: &mut [GrainMotion],
) {
    if !can_solve_impacts(params, passes) || bodies.len() < 4 {
        return;
    }
    let mass = bodies[0].mass;
    if bodies.iter().all(|b| b.mass == mass) || bodies.iter().all(|b| b.disp == [0; 3]) {
        return;
    }

    let nearby = Relations::for_impacts(bodies, links, params.contact_margin.max(0) as u32);
    solve_groups(bodies, &nearby, params, passes, out);
}

fn solve_groups(
    bodies: &[Body],
    nearby: &Relations,
    params: &SphereParams,
    passes: usize,
    out: &mut [GrainMotion],
) {
    let mut seen = vec![false; bodies.len()];
    let mut group = Vec::new();
    for root in 0..out.len() {
        if seen[root] || nearby.of(root).is_empty() {
            continue;
        }
        seen[root] = true;
        group.clear();
        group.push(root);
        let mut head = 0;
        while head < group.len() {
            for &j in nearby.of(group[head]) {
                let j = j as usize;
                if !std::mem::replace(&mut seen[j], true) {
                    group.push(j);
                }
            }
            head += 1;
        }
        // For at most `passes` members, every member's neighbours are
        // visible within `passes` edges of any owned member. A server cannot
        // mistake the visible fragment of a bigger component for this one.
        if !(4..=passes).contains(&group.len()) {
            continue;
        }
        group.sort_unstable_by_key(|&i| bodies[i].key);
        let members: Vec<&Body> = group.iter().map(|&i| &bodies[i]).collect();
        if members
            .iter()
            .any(|b| b.immovable || b.linked || b.mass <= 0.0)
        {
            continue;
        }
        let mut by_mass = members.clone();
        by_mass.sort_unstable_by(|a, b| b.mass.total_cmp(&a.mass));
        if !is_light_for(by_mass[by_mass.len() - 2], by_mass[1]) {
            continue;
        }
        if let Some(motions) = impact(&members, params, passes) {
            for (&i, motion) in group.iter().zip(motions) {
                if let Some(slot) = out.get_mut(i) {
                    *slot = motion;
                }
            }
        }
    }
}

struct Pair {
    link: Joined,
    start: Vec3,
}

impl Pair {
    fn relative(&self, motions: &[Vec3]) -> Vec3 {
        let Joined { a, b, .. } = self.link;
        minus(motions[a], motions[b])
    }
}

fn impact(bodies: &[&Body], params: &SphereParams, passes: usize) -> Option<Vec<GrainMotion>> {
    let free: Vec<Vec3> = bodies.iter().map(|b| b.disp.map(f64::from)).collect();
    let weights: Vec<f64> = bodies.iter().map(|b| 1.0 / f64::from(b.mass)).collect();
    let mut pairs = Vec::new();
    for (a, body) in bodies.iter().enumerate() {
        for (b, other) in bodies[..a].iter().enumerate() {
            let start =
                [0, 1, 2].map(|k| f64::from(body.motion.pos[k]) - f64::from(other.motion.pos[k]));
            let length = (f64::from(body.diameter) + f64::from(other.diameter)) * 0.5;
            if dot(start, start).sqrt() < length - EPS {
                return None;
            }
            pairs.push(Pair {
                link: Joined { a, b, length },
                start,
            });
        }
    }

    let mut velocity = free.clone();
    let mut offset = vec![[0.0; 3]; bodies.len()];
    let mut touched = vec![false; bodies.len()];
    let mut elapsed = 0.0;
    for event in 0..=passes {
        let left = 1.0 - elapsed;
        let first = pairs.iter().fold(f64::INFINITY, |first, p| {
            let at = advance(p.start, p.relative(&offset), 1.0);
            first.min(hit(at, p.relative(&velocity), p.link.length))
        });
        let dt = first.min(left);
        elapsed += dt;
        for (i, step) in offset.iter_mut().enumerate() {
            *step = advance(*step, velocity[i], dt);
            // Both ends of each linear segment must fit within the enlarged
            // search box. The norm of the deviation is convex on the segment.
            let correction = advance(*step, free[i], -elapsed);
            if dot(correction, correction).sqrt() > f64::from(bodies[i].diameter) {
                return None;
            }
        }
        if first > left {
            return if event > 0 {
                write_motions(bodies, params, &offset, &velocity, &touched)
            } else {
                None
            };
        }
        if event == passes {
            return None;
        }

        let mut links = Vec::new();
        let mut normals = Vec::new();
        for pair in &pairs {
            let at = advance(pair.start, pair.relative(&offset), 1.0);
            let distance = dot(at, at).sqrt();
            if distance <= pair.link.length + EPS {
                links.push(pair.link);
                normals.push(at.map(|x| x / distance));
            }
        }
        velocity = resolve_contacts(&velocity, &links, &normals, &weights, params, &mut touched)?;
    }
    None
}

fn resolve_contacts(
    incoming: &[Vec3],
    links: &[Joined],
    normals: &[Vec3],
    weights: &[f64],
    params: &SphereParams,
    touched: &mut [bool],
) -> Option<Vec<Vec3>> {
    let (velocity, impulses) = project(incoming, links, normals, weights)?;
    let mut degree = vec![0; weights.len()];
    for (link, &impulse) in links.iter().zip(&impulses) {
        if impulse > EPS {
            touched[link.a] = true;
            touched[link.b] = true;
            degree[link.a] += 1;
            degree[link.b] += 1;
        }
    }
    if degree.iter().all(|&n| n == 0) {
        return None;
    }
    if params.tangent_friction <= 0.0 {
        return Some(velocity);
    }

    // Apply one simultaneous tangential damping pass, split by contact
    // degree like the ordinary solver. Project again if it closes a contact.
    let mut rubbed = velocity.clone();
    for ((link, &normal), impulse) in links.iter().zip(normals).zip(impulses) {
        if impulse <= EPS {
            continue;
        }
        let (a, b) = (link.a, link.b);
        let relative = minus(velocity[a], velocity[b]);
        let tangent = advance(relative, normal, -dot(relative, normal));
        let split = (weights[a] * f64::from(degree[a]) + weights[b] * f64::from(degree[b]))
            / (weights[a] + weights[b]);
        let rub = f64::from(params.tangent_friction).min(1.0 / split) / (weights[a] + weights[b]);
        rubbed[a] = advance(rubbed[a], tangent, -rub * weights[a]);
        rubbed[b] = advance(rubbed[b], tangent, rub * weights[b]);
    }
    let (velocity, pushes) = project(&rubbed, links, normals, weights)?;
    for (link, &impulse) in links.iter().zip(&pushes) {
        if impulse > EPS {
            touched[link.a] = true;
            touched[link.b] = true;
        }
    }
    Some(velocity)
}

fn write_motions(
    bodies: &[&Body],
    params: &SphereParams,
    offset: &[Vec3],
    velocity: &[Vec3],
    touched: &[bool],
) -> Option<Vec<GrainMotion>> {
    bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let damping = if touched[i] {
                f64::from(params.linear_damping)
            } else {
                1.0
            };
            let vel = velocity[i].map(|v| (v * damping).round());
            let pos = [0, 1, 2].map(|k| f64::from(body.motion.pos[k]) + offset[i][k].round());
            if vel
                .iter()
                .any(|&v| v < f64::from(i16::MIN) || v > f64::from(i16::MAX))
                || pos
                    .iter()
                    .any(|&p| p < f64::from(i32::MIN) || p > f64::from(i32::MAX))
            {
                return None;
            }
            Some(GrainMotion {
                pos: pos.map(|p| p as i32),
                vel: vel.map(|v| v as i16),
                rest: 0,
            })
        })
        .collect()
}

/// Project onto nonclosing contact velocities in the mass metric. The
/// equality solve is the same as for links, but contacts can only push.
/// Drop tensile impulses and check the resulting complementarity conditions
/// before accepting a solve. Degenerate contact sets can fall back.
fn project(
    free: &[Vec3],
    links: &[Joined],
    normals: &[Vec3],
    weights: &[f64],
) -> Option<(Vec<Vec3>, Vec<f64>)> {
    let mut active: Vec<usize> = (0..links.len()).collect();
    let normal_speed = |v: &[Vec3], i: usize| dot(normals[i], minus(v[links[i].a], v[links[i].b]));
    let movable = vec![true; free.len()];
    loop {
        let rows: Vec<Joined> = active.iter().map(|&i| links[i]).collect();
        let axes: Vec<Vec3> = active.iter().map(|&i| normals[i]).collect();
        let closing: Vec<f64> = active.iter().map(|&i| -normal_speed(free, i)).collect();
        let matrix = LinkMatrix::new(&rows, &movable);
        let pushes = matrix.pulls(&axes, &closing, weights);
        if let Some((row, _)) = pushes
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .filter(|(_, p)| **p < -EPS)
        {
            active.remove(row);
            continue;
        }

        let mut velocity = free.to_vec();
        let mut impulses = vec![0.0; links.len()];
        for (&i, impulse) in active.iter().zip(pushes) {
            let impulse = impulse.max(0.0);
            let Joined { a, b, .. } = links[i];
            velocity[a] = advance(velocity[a], normals[i], impulse * weights[a]);
            velocity[b] = advance(velocity[b], normals[i], -impulse * weights[b]);
            impulses[i] = impulse;
        }
        let fits = impulses.iter().enumerate().all(|(i, &p)| {
            let speed = normal_speed(&velocity, i);
            speed >= -EPS && (p == 0.0 || speed.abs() <= EPS)
        });
        return fits.then_some((velocity, impulses));
    }
}

/// Time of first closing contact. Use the stable form of the smaller root.
fn hit(start: Vec3, step: Vec3, reach: f64) -> f64 {
    let toward = -dot(start, step);
    if toward <= EPS * reach {
        return f64::INFINITY;
    }
    let gap = dot(start, start) - reach * reach;
    if gap <= 2.0 * reach * EPS {
        return 0.0;
    }
    let discriminant = toward * toward - dot(step, step) * gap;
    if discriminant < 0.0 {
        f64::INFINITY
    } else {
        gap / (toward + discriminant.sqrt())
    }
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn minus(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|k| a[k] - b[k])
}

fn advance(a: Vec3, b: Vec3, time: f64) -> Vec3 {
    [0, 1, 2].map(|k| a[k] + b[k] * time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{SleepParams, SphereBody};

    #[test]
    fn impact_components_agree_with_shuffled_contacts() {
        let params = SphereParams {
            diameter: 2_000,
            gravity: [0; 3],
            walls: BoxWalls::OPEN,
            contact_margin: 500,
            linear_damping: 1.0,
            tangent_friction: 0.2,
            sleep: SleepParams::OFF,
        };
        let bodies = [
            (7_000, 0, 8_000, 1_000),
            (0, 0, 2_000, 1),
            (-7_000, 3_000, 8_000, 1_000),
            (2_000, 0, 2_000, 1),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (x, vx, diameter, mass))| {
            Body::new(
                i as u64,
                GrainMotion {
                    pos: [x, 0, 0],
                    vel: [vx, 0, 0],
                    rest: 0,
                },
                SphereBody { diameter, mass },
                false,
                &params,
            )
        })
        .collect::<Vec<_>>();
        let mut relations = Relations::for_impacts(&bodies, &LinkGroups::default(), 500);
        let mut plain = [bodies[0].motion; 4];
        let mut shuffled = plain;
        solve_groups(&bodies, &relations, &params, 10, &mut plain);
        relations.shuffle(|_| 0);
        solve_groups(&bodies, &relations, &params, 10, &mut shuffled);
        assert_eq!(plain, shuffled);
        assert!(plain.iter().all(|m| m.vel == [1_499, 0, 0]));
    }
}
