//! Jittered piles whose grains have keys, for the order-free solver.

use super::sand_scene::{lcg, shuffled, Pos, Vel, DIAMETER};
use latch_core::ecs::World;
use latch_core::scheduler::Key;

/// `count` grains on a lattice one diameter wide, `cols × rows` per layer,
/// each moved by up to `jitter` units per axis: (key, position). Same
/// positions as `spawn_jittered` up to the order they are drawn in.
pub fn jittered_grains(cols: usize, rows: usize, layers: usize, jitter: i32) -> Vec<(Key, Pos)> {
    let mut next = lcg(0x9E37_79B9_7F4A_7C15);
    let mut offset = || next(2 * jitter as u64 + 1) as i32 - jitter;
    let mut out = Vec::new();
    for i in 0..cols * rows * layers {
        let (layer, rest) = (i / (cols * rows), i % (cols * rows));
        let at = |n: usize, of: usize| (2 * n as i32 + 1 - of as i32) * DIAMETER / 2;
        let pos = Pos {
            x: at(rest % cols, cols) + offset(),
            y: (layer as i32 + 1) * DIAMETER + offset(),
            z: at(rest / cols, rows) + offset(),
        };
        out.push((Key(i as u64), pos));
    }
    out
}

/// A world holding `grains`, created in an order shuffled by `order`.
pub fn keyed_world(grains: &[(Key, Pos)], order: u64) -> World {
    let mut world = World::new();
    for i in shuffled(grains.len(), order) {
        let (key, pos) = grains[i];
        latch_core::spawn!(world, key, pos, Vel::ZERO);
    }
    world
}

/// A square pyramid, every grain in the dip of four below, on an open floor.
pub fn pyramid(base: i32) -> Vec<(Key, Pos)> {
    let mut grains = Vec::new();
    let rise = (f64::from(DIAMETER) / 2f64.sqrt()).ceil() as i32;
    for layer in 0..base {
        let side = base - layer;
        for i in 0..side * side {
            let at = |n: i32| (2 * n + 1 - side) * DIAMETER / 2;
            let pos = Pos { x: at(i % side), y: DIAMETER / 2 + layer * rise, z: at(i / side) };
            grains.push((Key(grains.len() as u64), pos));
        }
    }
    grains
}
