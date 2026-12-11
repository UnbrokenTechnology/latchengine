//! Regression: overlap in a deep pile stays bounded over a long run. PR #42
//! reached 100% of a diameter in a 200-layer pile by tick 1000.

mod common;

use common::limits_scene::params_for;
use common::pile_overlap::track_overlap;
use common::sand_scene::{spawn_jittered, world_with_rows_per_page, DIAMETER};
use latch_core::collision::ResolverConfig;

/// Worst single overlap allowed at any time, as a share of a diameter.
const BOUND: f64 = 1.0 / 3.0;

#[test]
fn overlap_stays_bounded_in_a_200_layer_pile() {
    // 8 x 8 grains per layer, random offsets of up to 300 units, 1,000 ticks.
    let mut world = world_with_rows_per_page(1 << 12);
    let half_width = spawn_jittered(&mut world, 8 * 8 * 200, 8, 300);
    let (worst, _) = track_overlap(&mut world, params_for(DIAMETER, half_width), ResolverConfig::default());
    println!("worst overlap so far at ticks 100/300/1000: {worst:?}");
    assert!(worst[2] < BOUND, "a pair overlapped by {:.0}% of a diameter", 100.0 * worst[2]);
}
