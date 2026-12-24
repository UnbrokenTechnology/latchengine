//! Storage: spawning, despawning and walking the pages of a column.

use crate::common::sand_scene::{move_all, shuffled, Pos, Vel};
use benchmark::benchmark;
use latch_core::ecs::{Entity, World};

fn position(i: usize) -> Pos {
    Pos {
        x: i as i32,
        y: 0,
        z: 0,
    }
}

fn populated(count: usize) -> (World, Vec<Entity>) {
    let mut world = World::new();
    let entities = (0..count)
        .map(|i| latch_core::spawn!(world, position(i), Vel::ZERO))
        .collect();
    (world, entities)
}

fn empty(count: usize) -> (World, usize) {
    (World::new(), count)
}

#[benchmark(setup = empty, args = [100_000], fresh)]
fn spawn((world, count): &mut (World, usize)) {
    for i in 0..*count {
        latch_core::spawn!(world, position(i), Vel::ZERO);
    }
}

/// A third of the entities, in no order, as after a while of play.
fn with_victims(count: usize) -> (World, Vec<Entity>) {
    let (world, entities) = populated(count);
    let victims = shuffled(count, 19)
        .into_iter()
        .take(count / 3)
        .map(|i| entities[i])
        .collect();
    (world, victims)
}

#[benchmark(setup = with_victims, args = [100_000], fresh)]
fn despawn_a_third((world, victims): &mut (World, Vec<Entity>)) {
    for &entity in victims.iter() {
        world.despawn(entity).unwrap();
    }
    world.flush_despawns().unwrap();
}

fn world_only(count: usize) -> World {
    populated(count).0
}

/// Read and write two columns in row order: the best case for the caches.
#[benchmark(setup = world_only, args = [100_000, 1_000_000])]
fn walk_two_columns(world: &mut World) {
    move_all(world, |p, v| (Pos { x: p.x ^ 1, ..p }, v));
}
