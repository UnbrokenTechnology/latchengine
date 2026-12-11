//! Measurements: the worst overlap left in a pile under gravity, by pile
//! depth, seams, grain size and iteration count. They print and assert
//! nothing (overlap in deep piles is not bounded today; see PR #42).
//! Run with `cargo test --release --test region_resolver_pile_overlap -- --ignored --nocapture`.

mod common;

use common::limits_scene::{one_region, params_with_gravity, spawn_silo};
use common::pile_overlap::{format_overlap, track_overlap};
use common::sand_scene::{spawn_jittered, world_with_rows_per_page, DIAMETER};
use latch_core::collision::ResolverConfig;

const GRAVITY: i16 = -50;
const COLS: usize = 12;

/// A 12 × 12 silo of touching grains, the box exactly as wide as the pile.
fn silo(diameter: i32, layers: usize, gravity: i16, config: ResolverConfig) -> String {
    let mut world = world_with_rows_per_page(1 << 12);
    let half_width = spawn_silo(&mut world, diameter, COLS, layers);
    format_overlap(track_overlap(&mut world, params_with_gravity(diameter, half_width, gravity), config))
}

/// A 12 × 12 pile with random offsets of up to 300 units, one spare
/// diameter of room in the box.
fn jittered(layers: usize, config: ResolverConfig) -> String {
    let mut world = world_with_rows_per_page(1 << 12);
    let half_width = spawn_jittered(&mut world, COLS * COLS * layers, COLS, 300);
    format_overlap(track_overlap(&mut world, params_with_gravity(DIAMETER, half_width, GRAVITY), config))
}

#[test]
#[ignore = "measurement"]
fn measure_overlap_by_depth() {
    println!("worst single overlap / diameter so far, 10 iterations, gravity -50");
    for layers in [10, 50, 200] {
        println!("  silo     {layers:3} layers, seams:      {}", silo(DIAMETER, layers, GRAVITY, ResolverConfig::default()));
        println!("  silo     {layers:3} layers, one region: {}", silo(DIAMETER, layers, GRAVITY, one_region()));
        println!("  jittered {layers:3} layers, seams:      {}", jittered(layers, ResolverConfig::default()));
        println!("  jittered {layers:3} layers, one region: {}", jittered(layers, one_region()));
    }
}

#[test]
#[ignore = "measurement"]
fn measure_overlap_by_grain_size() {
    println!("50-layer silo, seams, worst single overlap / diameter so far");
    for diameter in [200, 2_000, 20_000] {
        let scaled_g = (i32::from(GRAVITY) * diameter / DIAMETER).max(i32::from(i16::MIN)) as i16;
        println!("  d {diameter:6}, gravity    -50: {}", silo(diameter, 50, GRAVITY, ResolverConfig::default()));
        println!("  d {diameter:6}, gravity {scaled_g:6}: {}", silo(diameter, 50, scaled_g, ResolverConfig::default()));
    }
}

#[test]
#[ignore = "measurement"]
fn measure_overlap_by_iterations() {
    println!("jittered pile, seams, worst single overlap / diameter so far");
    for layers in [10, 200] {
        for iterations in [10, 20, 40, 80] {
            let config = ResolverConfig { iterations, ..ResolverConfig::default() };
            println!("  {layers:3} layers, {iterations:2} iterations: {}", jittered(layers, config));
        }
    }
}
