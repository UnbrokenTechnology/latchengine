//! The spatial hash must find exactly the pairs a brute-force O(n²) scan
//! finds, whatever the ratio of query radius to cell size (issue #15).

use latch_core::define_component;
use latch_core::ecs::{
    Entity, RelationAccelerator, RelationBuffer, RelationType, SpatialHashConfig,
    SpatialHashGrid, World,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Pos {
    x: i32,
    y: i32,
}
define_component!(Pos, 15_001, "SpatialHashFindsAllPairsPos");

const CONTACT: RelationType = RelationType::new(1);

fn pair(a: Entity, b: Entity) -> (u32, u32) {
    (a.index().min(b.index()), a.index().max(b.index()))
}

/// Spawn `count` entities at fixed pseudo-random positions in a square.
fn spawn_scattered(world: &mut World, count: usize, extent: i32) -> Vec<(Entity, Pos)> {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) % extent as u64) as i32
    };
    (0..count)
        .map(|_| {
            let pos = Pos { x: next(), y: next() };
            (latch_core::spawn!(world, pos), pos)
        })
        .collect()
}

fn brute_force_pairs(entities: &[(Entity, Pos)], radius: i32) -> BTreeSet<(u32, u32)> {
    let radius_sq = i64::from(radius) * i64::from(radius);
    let mut pairs = BTreeSet::new();
    for (i, &(a, pa)) in entities.iter().enumerate() {
        for &(b, pb) in &entities[i + 1..] {
            let dx = i64::from(pa.x - pb.x);
            let dy = i64::from(pa.y - pb.y);
            if dx * dx + dy * dy <= radius_sq {
                pairs.insert(pair(a, b));
            }
        }
    }
    pairs
}

fn grid_pairs(world: &World, cell_size: i32, radius: i32) -> Vec<(u32, u32)> {
    let config = SpatialHashConfig::new(Pos::component_id(), cell_size, radius, CONTACT);
    let mut grid = SpatialHashGrid::new(config);
    let mut buffer = RelationBuffer::new(1024, 64);
    grid.rebuild(world, &mut buffer);
    buffer.iter().map(|r| pair(r.entity_a, r.entity_b)).collect()
}

fn assert_grid_matches_brute_force(cell_size: i32, radius: i32) {
    let mut world = World::new();
    let entities = spawn_scattered(&mut world, 2_000, 40_000);
    let expected = brute_force_pairs(&entities, radius);
    assert!(!expected.is_empty(), "test positions must produce contacts");

    let found = grid_pairs(&world, cell_size, radius);
    let found_set: BTreeSet<(u32, u32)> = found.iter().copied().collect();
    assert_eq!(found.len(), found_set.len(), "a pair was emitted twice");
    let missed = expected.difference(&found_set).count();
    let extra = found_set.difference(&expected).count();
    assert_eq!(
        (missed, extra),
        (0, 0),
        "cell {cell_size}, radius {radius}: {} expected pairs, {} found",
        expected.len(),
        found_set.len()
    );
}

#[test]
fn radius_twice_the_cell_size_like_poc4() {
    assert_grid_matches_brute_force(1_000, 2_000);
}

#[test]
fn radius_not_a_multiple_of_the_cell_size() {
    assert_grid_matches_brute_force(700, 2_000);
}

#[test]
fn radius_equal_to_the_cell_size() {
    assert_grid_matches_brute_force(2_000, 2_000);
}

#[test]
fn radius_smaller_than_the_cell_size() {
    assert_grid_matches_brute_force(3_000, 2_000);
}

#[test]
fn issue_reproduction_two_particles_1900_apart() {
    let mut world = World::new();
    let a = latch_core::spawn!(world, Pos { x: 500, y: 0 });
    let b = latch_core::spawn!(world, Pos { x: 2_400, y: 0 });
    assert_eq!(grid_pairs(&world, 1_000, 2_000), vec![pair(a, b)]);
}
