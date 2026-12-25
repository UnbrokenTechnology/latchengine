//! Measure how much spheres still overlap.

use super::{GrainComponents, PenetrationReport, ResolverError};
use crate::ecs::{Component, World};

/// Overlap in the current buffer between every pair of grains holding `G`'s
/// components, over all archetypes. A diagnostic: it copies the positions.
pub fn measure_penetration<G: GrainComponents>(
    world: &World,
    diameter: i32,
) -> Result<PenetrationReport, ResolverError> {
    if diameter <= 0 {
        return Err(ResolverError::BadDiameter(diameter));
    }
    let positions = collect_positions::<G>(world)?;
    let cell_of = |p: [i32; 3]| (p[1].div_euclid(diameter), p[2].div_euclid(diameter), p[0].div_euclid(diameter));
    let mut order: Vec<((i32, i32, i32), u32)> = positions
        .iter()
        .enumerate()
        .map(|(i, &p)| (cell_of(p), i as u32))
        .collect();
    order.sort_unstable();

    let d = f64::from(diameter);
    let mut report = PenetrationReport::default();
    for &((cy, cz, cx), i) in &order {
        let pi = positions[i as usize];
        for ny in cy.saturating_sub(1)..=cy.saturating_add(1) {
            for nz in cz.saturating_sub(1)..=cz.saturating_add(1) {
                // Cells (ny, nz, cx-1..=cx+1) are consecutive in the order.
                let lo = order.partition_point(|e| e.0 < (ny, nz, cx.saturating_sub(1)));
                let hi = order.partition_point(|e| e.0 <= (ny, nz, cx.saturating_add(1)));
                for &(_, j) in &order[lo..hi] {
                    if j <= i {
                        continue;
                    }
                    let pj = positions[j as usize];
                    let dist_sq: f64 = (0..3).map(|a| f64::from(pi[a]) - f64::from(pj[a])).map(|d| d * d).sum();
                    let overlap = d - dist_sq.sqrt();
                    if overlap > 0.0 {
                        report.overlapping_pairs += 1;
                        report.total += overlap;
                        report.max = report.max.max(overlap);
                    }
                }
            }
        }
    }
    Ok(report)
}

fn collect_positions<G: GrainComponents>(world: &World) -> Result<Vec<[i32; 3]>, ResolverError> {
    let mut positions = Vec::new();
    for &arch in world.archetypes_with(<G::Position as Component>::id()) {
        let Some(storage) = world.storage(arch) else { continue };
        let Ok(vel_col) = storage.column(<G::Velocity as Component>::id()) else { continue };
        let pos = storage
            .column(<G::Position as Component>::id())?
            .pages_read_typed::<G::Position>()?;
        let vel = vel_col.pages_read_typed::<G::Velocity>()?;
        for (pos_page, vel_page) in pos.pages().iter().zip(vel.pages().iter()) {
            for (&p, &v) in pos_page.iter().zip(vel_page.iter()) {
                positions.push(G::load(p, v).pos);
            }
        }
    }
    Ok(positions)
}
