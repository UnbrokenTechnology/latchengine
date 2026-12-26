//! The grid, the BVH and the inverted index find exactly what a loop over
//! all entities finds, for several seeds, world shapes and cell sizes (issue #33).

mod common;

use common::query_scene::*;
use latch_core::ecs::query::*;
use latch_core::ecs::{EntityBuilder, World};
use latch_core::{Key, LevelBox, Position};
use std::collections::BTreeMap;

// As far as a range can go.
latch_core::define_world_limits!(Whole { look: 21474.8 METERS, widest_body: 21474.8 METERS });
latch_core::define_range!(Anywhere, 21474.8 METERS in Whole);
const FARTHEST: i32 = Anywhere::full().units();

const SEEDS: [u64; 4] = [1, 2, 3, 0xDEAD_BEEF];

fn build<T: latch_core::ecs::Component, V: QueryView<T>>(mut view: V, world: &World) -> V {
    view.build(&ViewSource::of(world)).unwrap();
    view
}

/// Points to ask about: on entities, between them and at the world's edge.
fn points(seed: u64, things: &[Thing], reach: [i64; 3]) -> Vec<Position> {
    let mut random = Random(seed ^ 0xA5A5);
    let mut points: Vec<_> = (0..30).map(|_| random.position(reach)).collect();
    points.extend(things.iter().take(30).map(|t| t.at));
    points.extend([i32::MIN, i32::MAX].map(|v| Position { x: v, y: v, z: v }));
    points
}

#[test]
fn an_empty_world_has_no_answers() {
    let grid: SpatialGrid = build::<Position, _>(SpatialGrid::new(1), &World::new());
    assert!(
        grid.is_empty()
            && grid
                .nearest(Position::default(), Anywhere::full(), |_| true)
                .is_none()
    );
}

#[test]
fn grid_finds_what_a_loop_finds() {
    let mut found_any = 0;
    for seed in SEEDS {
        for (name, reach) in SHAPES {
            let things = things(seed, 1_500, reach);
            let world = world(&things);
            for cell in [7_000, 60_000, 1_000_000, u32::MAX] {
                let grid: SpatialGrid = build::<Position, _>(SpatialGrid::new(cell), &world);
                assert_eq!(grid.len(), things.len());
                for point in points(seed, &things, reach) {
                    for radius in [-1, 0, 50_000, 250_000, FARTHEST] {
                        let mut found = Vec::new();
                        let distance = Anywhere::up_to(radius);
                        grid.for_each_near(point, distance, |n| found.push(n));
                        // By cell (z, y, x), then key.
                        let cell_of =
                            |v: i32| (i64::from(v) - i64::from(i32::MIN)) / i64::from(cell);
                        let order = |n: &Near| {
                            let p = n.position;
                            (cell_of(p.z), cell_of(p.y), cell_of(p.x), n.key)
                        };
                        assert!(
                            found.is_sorted_by_key(order),
                            "{name}, cell {cell}, radius {radius}"
                        );
                        let expected = if radius < 0 {
                            vec![]
                        } else {
                            centers_near(&things, point, radius)
                        };
                        let closest = expected
                            .iter()
                            .filter(|n| n.key.0 % 2 == 0)
                            .min_by_key(|n| (n.distance_squared, n.key));
                        assert_eq!(
                            grid.nearest(point, distance, |k| k.0 % 2 == 0),
                            closest.copied()
                        );
                        found_any += expected.len();
                        assert_eq!(
                            sorted(found),
                            expected,
                            "{name}, seed {seed}, cell {cell}, radius {radius}"
                        );
                    }
                }
            }
        }
    }
    assert!(found_any > 100_000);
}

#[test]
fn bvh_finds_what_a_loop_finds() {
    let (mut hit, mut touched) = (0, 0);
    for seed in SEEDS {
        for (name, reach) in SHAPES {
            for n in [0, 1, 8, 9, 33, 1_500] {
                let things = things(seed, n, reach);
                let bvh: Bvh = build::<Position, _>(Bvh::default(), &world(&things));
                assert_eq!(bvh.len(), n);
                let points = points(seed, &things, reach);
                for &point in &points {
                    for radius in [-1, 0, 50_000, 250_000, FARTHEST] {
                        let mut found = Vec::new();
                        bvh.for_each_near(point, Anywhere::up_to(radius), |n| found.push(n));
                        let expected = if radius < 0 {
                            vec![]
                        } else {
                            surfaces_near(&things, point, radius)
                        };
                        touched += expected.len();
                        assert_eq!(
                            sorted(found),
                            expected,
                            "{name}, seed {seed}, radius {radius}"
                        );
                    }
                }
                let mut hits = Vec::new();
                let ends = points.iter().zip(points.iter().cycle().skip(17));
                let along_axis = points.iter().map(|&p| {
                    (
                        p,
                        Position {
                            x: p.x,
                            y: i32::MAX,
                            z: p.z,
                        },
                    )
                });
                for (a, b) in ends.map(|(&a, &b)| (a, b)).chain(along_axis) {
                    let ray = Ray::within::<Anywhere>(a, b);
                    // `b`, or as far toward it as the range goes.
                    let b = ray.at(Ray::STEPS);
                    let expected = on_ray(&things, a, b);
                    bvh.hits(&ray, &mut hits);
                    let found: Vec<_> = hits.iter().map(|h| (h.step, h.key)).collect();
                    assert_eq!(found, expected, "{name}, seed {seed}, {a:?} to {b:?}");
                    let first = bvh.first_hit(&ray);
                    assert_eq!(first.map(|h| (h.step, h.key)), expected.first().copied());
                    let odd = |k: Key| k.0 % 2 == 1;
                    let other = bvh.first_hit_where(&ray, odd).map(|h| (h.step, h.key));
                    assert_eq!(other, expected.iter().copied().find(|h| odd(h.1)));
                    hit += expected.len();
                }
            }
        }
    }
    assert!(
        hit > 1_000 && touched > 100_000,
        "{hit} hits, {touched} near"
    );
}

#[test]
fn index_lists_what_a_loop_lists() {
    for seed in SEEDS {
        for n in [0, 1, 40_000] {
            let things = things(seed, n, SHAPES[0].1);
            let index: InvertedIndex =
                build::<Faction, _>(InvertedIndex::default(), &world(&things));
            let mut expected: BTreeMap<u64, Vec<Key>> = BTreeMap::new();
            for thing in &things {
                expected
                    .entry(u64::from(thing.faction.0))
                    .or_default()
                    .push(thing.key);
            }
            expected.values_mut().for_each(|keys| keys.sort());
            let found: Vec<_> = index.values().map(|(v, keys)| (v, keys.to_vec())).collect();
            assert_eq!(found, expected.clone().into_iter().collect::<Vec<_>>());
            for value in [0, 1, 3_000, 6_000, u64::MAX] {
                let keys = expected.get(&value).map_or(&[][..], |k| k);
                assert_eq!(index.get(value), keys);
            }
        }
    }
}

/// Boxes at any angle, against a textbook slab test in floating point. Rays
/// that only graze a box (within 0.1 mm) may go either way.
#[test]
fn rays_meet_turned_boxes_where_they_should() {
    let (mut hits, mut misses) = (0, 0);
    for seed in SEEDS {
        let mut random = Random(seed);
        for turned in [false, true] {
            for _ in 0..3_000 {
                let mut meters = |lo: i64, hi: i64| f64::from(random.within(lo, hi)) / 1000.;
                let center = [0; 3].map(|_| meters(-3_000, 3_000));
                let size = [0; 3].map(|_| meters(50, 8_000));
                let angles = [0; 3].map(|_| {
                    if turned {
                        meters(-180_000, 180_000)
                    } else {
                        0.
                    }
                });
                let a = [0; 3].map(|_| meters(-12_000, 12_000));
                let b = [0; 3].map(|_| meters(-12_000, 12_000));
                let position = |p: [f64; 3]| Position::meters(p[0], p[1], p[2]).unwrap();

                let level_box = LevelBox::meters(center, size)
                    .unwrap()
                    .rotated(angles)
                    .unwrap();
                let mut world = World::new();
                world
                    .spawn(EntityBuilder::new().with(level_box).with(Key(5)))
                    .unwrap();
                let bvh: Bvh = build::<Position, _>(Bvh::default(), &world);
                let hit = bvh.first_hit(&Ray::within::<Anywhere>(position(a), position(b)));

                let slab = |grow: f64| slab(center, size.map(|s| s / 2. + grow), angles, a, b);
                match (slab(-1e-4), slab(1e-4)) {
                    (Some(inner), Some(outer)) => {
                        let step =
                            f64::from(hit.expect("a clear hit").step) / f64::from(Ray::STEPS);
                        assert!(
                            outer - 1e-9 <= step && step <= inner + 1e-9,
                            "{outer} {step} {inner}"
                        );
                        hits += 1;
                    }
                    (None, None) => {
                        assert_eq!(hit, None);
                        misses += 1;
                    }
                    _ => {}
                }
                // From the start point, a ball that just reaches it or not.
                let away = distance(center, size, angles, a);
                for (reach, found) in [(away - 1e-4, away == 0.), (away + 1e-4, true)] {
                    if reach >= 0. {
                        let mut count = 0;
                        let reach_units = Anywhere::up_to((reach * 1e5) as i32);
                        bvh.for_each_near(position(a), reach_units, |_| count += 1);
                        assert_eq!(count == 1, found, "distance {away}, reach {reach}");
                    }
                }
            }
        }
    }
    assert!(
        hits > 1_000 && misses > 1_000,
        "{hits} hits, {misses} misses"
    );
}

/// `p` relative to the box, turned back: about world Z, then Y, then X.
fn local(center: [f64; 3], angles: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    let [mut x, mut y, mut z] = [0, 1, 2].map(|i| p[i] - center[i]);
    let turn = |degrees: f64| (-degrees).to_radians().sin_cos();
    let (s, c) = turn(angles[2]);
    (x, y) = (c * x - s * y, s * x + c * y);
    let (s, c) = turn(angles[1]);
    (x, z) = (c * x + s * z, c * z - s * x);
    let (s, c) = turn(angles[0]);
    (y, z) = (c * y - s * z, s * y + c * z);
    [x, y, z]
}

fn slab(
    center: [f64; 3],
    half: [f64; 3],
    angles: [f64; 3],
    a: [f64; 3],
    b: [f64; 3],
) -> Option<f64> {
    let (a, b) = (local(center, angles, a), local(center, angles, b));
    let (mut enter, mut leave) = (0f64, 1f64);
    for i in 0..3 {
        let d = b[i] - a[i];
        let (t, u) = ((-half[i] - a[i]) / d, (half[i] - a[i]) / d);
        enter = enter.max(t.min(u));
        leave = leave.min(t.max(u));
    }
    (enter <= leave).then_some(enter)
}

fn distance(center: [f64; 3], size: [f64; 3], angles: [f64; 3], p: [f64; 3]) -> f64 {
    let p = local(center, angles, p);
    (0..3)
        .map(|i| (p[i].abs() - size[i] / 2.).max(0.).powi(2))
        .sum::<f64>()
        .sqrt()
}

#[test]
fn a_ray_aimed_at_an_entity_without_a_size_passes_through() {
    let at = |x| Position { x, y: 0, z: 0 };
    let mut world = World::new();
    for (key, x) in [(1, 0), (2, 100_000)] {
        world
            .spawn(EntityBuilder::new().with(Key(key)).with(at(x)))
            .unwrap();
    }
    let bvh: Bvh = build::<Position, _>(Bvh::default(), &world);
    // From the one to the other, and through both.
    for (from, to) in [(0, 100_000), (-5, 200_000)] {
        assert_eq!(bvh.first_hit(&Ray::within::<Anywhere>(at(from), at(to))), None);
    }
}
