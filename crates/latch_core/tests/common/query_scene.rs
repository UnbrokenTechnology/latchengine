//! Scenes for the query views and the answers of a plain loop over all
//! entities, written without the engine's shape code.

use latch_core::collision::SphereBody;
use latch_core::ecs::query::{Near, Ray};
use latch_core::ecs::{EntityBuilder, PageBudget, World};
use latch_core::{define_component, Body, Key, Position};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Faction(pub u32);
define_component!(Faction { 0 }, "query_views.Faction");

impl latch_core::ecs::query::Attribute for Faction {
    fn attribute(&self) -> u64 {
        u64::from(self.0)
    }
}

/// SplitMix64.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `lo..=hi`.
    pub fn within(&mut self, lo: i64, hi: i64) -> i32 {
        (lo + (self.next() % (hi - lo + 1) as u64) as i64) as i32
    }

    pub fn position(&mut self, reach: [i64; 3]) -> Position {
        let [x, y, z] = reach.map(|r| self.within(-r, r));
        Position { x, y, z }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Thing {
    pub key: Key,
    pub at: Position,
    pub faction: Faction,
    pub radius: i32,
    pub half_segment: i32,
}

/// Where the entities lie: half reach along x, y and z.
pub const SHAPES: [(&str, [i64; 3]); 4] = [
    ("room", [400_000, 400_000, 400_000]),
    ("flat", [1_500_000, 0, 1_500_000]),
    ("line", [4_000_000, 3_000, 0]),
    ("whole world", [2_147_483_647; 3]),
];

/// `n` entities: points, balls and capsules from 1 mm to 3 m, some on the
/// same spot, some far away from the rest. Keys are in no order.
pub fn things(seed: u64, n: usize, reach: [i64; 3]) -> Vec<Thing> {
    let mut random = Random(seed);
    let mut all: Vec<Thing> = Vec::new();
    for i in 0..n {
        let mut at = random.position(reach);
        match random.next() % 40 {
            0 if i > 0 => at = all[random.next() as usize % i].at,
            1 => at.x = random.within(i64::from(i32::MIN), i64::from(i32::MAX)),
            _ => {}
        }
        let (mut radius, mut half_segment) = (0, 0);
        let size = random.next() % 10;
        if size > 1 {
            let top = if size == 9 { 300_000 } else { 20_000 };
            radius = random.within(100, top);
        }
        if size > 6 {
            half_segment = random.within(1, 100_000);
        }
        all.push(Thing {
            key: Key(random.next()),
            at,
            faction: Faction((random.next() % 7) as u32 * 1000),
            radius,
            half_segment,
        });
    }
    all
}

pub fn builder(thing: &Thing) -> EntityBuilder {
    let builder = EntityBuilder::new().with(thing.at).with(thing.faction);
    let metres = |units: i32| f64::from(units) / 100_000.;
    match (thing.radius, thing.half_segment) {
        (0, _) => builder,
        (radius, 0) => builder.with(SphereBody {
            diameter: radius * 2,
            mass: 1,
        }),
        (radius, half) => {
            builder.with(Body::capsule(metres(radius), metres(2 * (radius + half))).unwrap())
        }
    }
}

pub fn world(things: &[Thing]) -> World {
    let mut world = World::with_page_budget(PageBudget::detect());
    for thing in things {
        world.spawn(builder(thing).with(thing.key)).unwrap();
    }
    world
}

fn parts(p: Position) -> [i128; 3] {
    [p.x, p.y, p.z].map(i128::from)
}

/// Squared distance from the point `p` (in units / `scale`) to the straight
/// part of the capsule, times `scale` squared.
fn to_segment(p: [i128; 3], thing: &Thing, scale: i128) -> i128 {
    let c = parts(thing.at);
    let h = i128::from(thing.half_segment) * scale;
    let mut away = [0, 1, 2].map(|i| p[i] - c[i] * scale);
    away[1] = (away[1].abs() - h).max(0);
    // Far things would not fit; so far away is outside anyway.
    if away.iter().any(|a| a.abs() > 1 << 62) {
        return i128::MAX;
    }
    away.iter().map(|a| a * a).sum()
}

fn near(point: Position, thing: &Thing) -> Near {
    let (p, c) = (parts(point), parts(thing.at));
    Near {
        key: thing.key,
        position: thing.at,
        distance_squared: (0..3).map(|i| (p[i] - c[i]).unsigned_abs().pow(2)).sum(),
    }
}

/// Centres within `radius`, by key.
pub fn centres_near(things: &[Thing], point: Position, radius: i32) -> Vec<Near> {
    let most = u128::from(radius.unsigned_abs()).pow(2);
    let all = things.iter().map(|t| near(point, t));
    sorted(all.filter(|n| n.distance_squared <= most).collect())
}

/// Surfaces within `radius`, by key.
pub fn surfaces_near(things: &[Thing], point: Position, radius: i32) -> Vec<Near> {
    let close = |t: &&Thing| {
        let most = i128::from(t.radius) + i128::from(radius);
        to_segment(parts(point), t, 1) <= most * most
    };
    sorted(
        things
            .iter()
            .filter(close)
            .map(|t| near(point, t))
            .collect(),
    )
}

pub fn sorted(mut found: Vec<Near>) -> Vec<Near> {
    found.sort_by_key(|n| n.key);
    found
}

const STEPS: i128 = Ray::STEPS as i128;

/// First step of the ray from `a` to `b` whose point is in the thing. The
/// distance falls, then rises: find its lowest step, then the first inside.
/// A thing without a size is never hit.
pub fn first_step(thing: &Thing, a: Position, b: Position) -> Option<u32> {
    if thing.radius == 0 {
        return None;
    }
    let (a, b) = (parts(a), parts(b));
    let away = |step: i128| {
        let p = [0, 1, 2].map(|i| a[i] * STEPS + (b[i] - a[i]) * step);
        to_segment(p, thing, STEPS)
    };
    let most = (i128::from(thing.radius) * STEPS).pow(2);
    let (mut lo, mut hi) = (0, STEPS);
    while lo < hi {
        let middle = (lo + hi) / 2;
        let (here, next) = (away(middle), away(middle + 1));
        if here == i128::MAX && next == i128::MAX {
            // Both far away: go towards the thing.
            let c = parts(thing.at);
            let ahead: bool = (0..3)
                .map(|i| {
                    (b[i] - a[i]) as f64
                        * ((c[i] - a[i]) as f64
                            - (b[i] - a[i]) as f64 * (middle as f64 / STEPS as f64))
                })
                .sum::<f64>()
                > 0.;
            if ahead {
                lo = middle + 1
            } else {
                hi = middle
            }
        } else if here <= most || here <= next {
            hi = middle;
        } else {
            lo = middle + 1;
        }
    }
    if away(lo) > most {
        return None;
    }
    let (mut first, mut inside) = (0, lo);
    while first < inside {
        let middle = (first + inside) / 2;
        if away(middle) <= most {
            inside = middle
        } else {
            first = middle + 1
        }
    }
    Some(first as u32)
}

/// Everything on the ray as (step, key), nearest first.
pub fn on_ray(things: &[Thing], a: Position, b: Position) -> Vec<(u32, Key)> {
    let mut hits: Vec<_> = things
        .iter()
        .filter_map(|t| Some((first_step(t, a, b)?, t.key)))
        .collect();
    hits.sort();
    hits
}
