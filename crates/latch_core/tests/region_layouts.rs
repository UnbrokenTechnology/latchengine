//! An unrelated game component must never select a collision layer.
mod common;

use common::keyed_pile::jittered_grains;
use common::sand_scene::{params, shuffled, Pos, Sand, Vel};
use latch_core::collision::*;
use latch_core::define_component;
use latch_core::ecs::{EntityBuilder, PageBudget, World};
use latch_core::scheduler::{Key, Schedule, Simulation, System, TickInputs};
use std::num::NonZeroUsize;

#[derive(Clone, Copy)]
struct Tag(u32);
define_component!(Tag, 9111, "Tag");
#[derive(Clone, Copy)]
struct Team(u32);
define_component!(Team, 9112, "Team");
#[derive(Clone, Copy)]
struct Colour(u32);
define_component!(Colour, 9113, "Colour");
#[derive(Clone, Copy)]
struct Quest(u32);
define_component!(Quest, 9114, "Quest");

fn ball(p: Pos, v: Vel, layout: usize) -> EntityBuilder {
    let mut b = EntityBuilder::new().with(p).with(v);
    if layout & 1 != 0 {
        b = b.with(Tag(1));
    }
    if layout & 2 != 0 {
        b = b.with(Team(2));
    }
    if layout & 4 != 0 {
        b = b.with(Colour(3));
    }
    if layout & 8 != 0 {
        b = b.with(Quest(4));
    }
    b
}

fn simulation(model: SphereParams, order_free: bool, tiny: bool) -> Simulation {
    let mut resolver = RegionResolver::new(
        model,
        ResolverConfig {
            order_free,
            ..Default::default()
        },
    );
    let system = System::new("solve")
        .writes::<Pos>()
        .writes::<Vel>()
        .run_world(move |w, _| {
            resolver.run::<Sand>(w)?;
            Ok(())
        });
    let schedule = Schedule::build(vec![system]).unwrap();
    if tiny {
        Simulation::with_page_budget(
            schedule,
            42,
            PageBudget::with_l2_bytes(NonZeroUsize::new(96).unwrap()),
        )
    } else {
        Simulation::new(schedule, 42)
    }
}

fn state(s: &Simulation, i: u64) -> (Pos, Vel) {
    (s.get(Key(i)).unwrap(), s.get(Key(i)).unwrap())
}

#[test]
fn scheduled_pair_stops_at_one_diameter() {
    for order_free in [false, true] {
        for tagged in [false, true] {
            let mut model = params(10000);
            model.walls = BoxWalls::OPEN;
            let mut s = simulation(model, order_free, false);
            for i in 0..2 {
                s.spawn(
                    Key(i),
                    ball(
                        Pos::at([2100 * i as i32, 0, 0]),
                        Vel {
                            x: 150 - 300 * i as i16,
                            ..Vel::ZERO
                        },
                        usize::from(tagged && i == 1),
                    ),
                )
                .unwrap();
            }
            s.tick(&TickInputs::new()).unwrap();
            assert_eq!(state(&s, 1).0.x - state(&s, 0).0.x, 2000);
            assert_eq!(state(&s, 1).0.y, -50);
        }
    }
}

fn pile(layouts: usize, tiny: bool) -> Simulation {
    let mut s = simulation(params(5000), false, tiny);
    let grains = jittered_grains(4, 4, 6, 180);
    for i in shuffled(grains.len(), layouts as u64) {
        let (key, p) = grains[i];
        s.spawn(key, ball(p, Vel::ZERO, i % layouts)).unwrap();
    }
    s
}

#[test]
fn same_pile_across_pages_workers_layouts_and_restore() {
    let run = |layouts, workers| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap()
            .install(|| {
                let mut s = pile(layouts, layouts != 1);
                let mut history = Vec::new();
                for tick in 0..60 {
                    s.tick(&TickInputs::new()).unwrap();
                    if tick == 15 {
                        let snapshot = s.save();
                        s.tick(&TickInputs::new()).unwrap();
                        s.restore(&snapshot).unwrap();
                    }
                    if tick == 16 {
                        for i in 0..96 {
                            let layout = i as usize % layouts;
                            assert_eq!(
                                s.get::<Team>(Key(i)).map(|v| v.0),
                                (layout & 2 != 0).then_some(2)
                            );
                            assert_eq!(
                                s.get::<Colour>(Key(i)).map(|v| v.0),
                                (layout & 4 != 0).then_some(3)
                            );
                            assert_eq!(
                                s.get::<Quest>(Key(i)).map(|v| v.0),
                                (layout & 8 != 0).then_some(4)
                            );
                        }
                    }
                    history.push((0..96).map(|i| state(&s, i)).collect::<Vec<_>>());
                }
                history
            })
    };
    let reference = run(1, 1);
    for layouts in [2, 3, 16] {
        for (tick, frame) in run(layouts, 4).iter().enumerate() {
            for i in 0..96 {
                assert_eq!(
                    frame[i], reference[tick][i],
                    "layouts {layouts}, tick {tick}, key {i}"
                );
            }
        }
    }
}

#[test]
fn adding_and_removing_a_tag_preserves_motion() {
    let mut reference = pile(1, false);
    let mut changed = pile(1, false);
    for tick in 0..40 {
        if tick == 4 || tick == 20 {
            let (p, v) = state(&changed, 5);
            changed.despawn(Key(5)).unwrap();
            changed
                .spawn(Key(5), ball(p, v, usize::from(tick == 4)))
                .unwrap();
        }
        for s in [&mut reference, &mut changed] {
            s.tick(&TickInputs::new()).unwrap();
        }
        assert_eq!(
            changed.get::<Tag>(Key(5)).map(|t| t.0),
            (4..20).contains(&tick).then_some(1)
        );
        for i in 0..96 {
            assert_eq!(
                state(&changed, i),
                state(&reference, i),
                "tick {tick}, key {i}"
            );
        }
    }
}

#[test]
fn removing_support_wakes_the_stack_across_layouts() {
    let mut w = World::new();
    let mut solver = RegionResolver::new(params(5000), Default::default());
    let ids: Vec<_> = (0..5)
        .map(|i| {
            w.spawn(ball(
                Pos::at([0, 1000 + i * 2000, 0]),
                Vel::ZERO,
                i as usize,
            ))
            .unwrap()
        })
        .collect();
    let mut stats = ResolverStats::default();
    for _ in 0..300 {
        stats = solver.run::<Sand>(&mut w).unwrap();
        w.swap_buffers();
        if stats.asleep == 5 {
            break;
        }
    }
    assert_eq!(stats.asleep, 5);
    let stack = common::sand_scene::states_by_entity(&w);
    assert!(
        stack[4].1.y > 8_500,
        "the top grain must still be on the stack"
    );
    w.despawn(ids[0]).unwrap();
    w.flush_despawns().unwrap();
    // A position alone does not replace the missing support.
    w.spawn(EntityBuilder::new().with(Pos::at([0, 1000, 0])))
        .unwrap();
    solver.wake_box(BoxWalls {
        min: [-1000, 0, -1000],
        max: [1000, 4000, 1000],
    });
    let stats = solver.run::<Sand>(&mut w).unwrap();
    assert_eq!((stats.grains, stats.woken, stats.asleep), (4, 4, 0));
}

#[test]
fn locked_cluster_spans_layouts_and_falls_when_floor_moves() {
    let mut model = params(5000);
    let mut solver = RegionResolver::new(
        model,
        ResolverConfig {
            lock_sleeping: true,
            ..Default::default()
        },
    );
    // Two worlds with the same layout sizes and motions but different keys.
    // The cheap locked tick must not keep the previous cluster name.
    for (first_key, ticks) in [(7, 2), (19, 6)] {
        let mut w = World::new();
        for i in [3, 0, 2, 1] {
            w.spawn(
                ball(
                    Pos::at([0, 1000 + i * 2000, 0]),
                    Vel {
                        rest: model.sleep.ticks,
                        ..Vel::ZERO
                    },
                    i as usize % 2,
                )
                .with(Key(first_key + i as u64)),
            )
            .unwrap();
        }
        for tick in 0..ticks {
            if tick == 2 {
                model.walls.min[1] -= 20000;
                solver.set_params(model);
            }
            let stats = solver.run::<Sand>(&mut w).unwrap();
            w.swap_buffers();
            assert_eq!(stats.falling, if tick >= 2 { 4 } else { 0 });
            let clusters = solver.locked_clusters();
            assert_eq!(clusters.len(), 1);
            assert_eq!((clusters[0].key, clusters[0].grains), (first_key, 4));
        }
    }
}

#[test]
fn linked_balls_keep_their_distance_in_different_layouts() {
    let mut s = simulation(params(20000), true, true);
    for i in 0..2 {
        s.spawn(
            Key(i),
            ball(
                Pos::at([4000 * i as i32, 10000, 0]),
                Vel {
                    x: 500 * i as i16,
                    ..Vel::ZERO
                },
                i as usize,
            ),
        )
        .unwrap();
    }
    s.spawn(
        Key(2),
        EntityBuilder::new()
            .with(DistanceLink::new(Key(0), Key(1), 4000))
            .with(Team(2)),
    )
    .unwrap();
    for _ in 0..10 {
        s.tick(&TickInputs::new()).unwrap();
        assert!((state(&s, 1).0.x - state(&s, 0).0.x - 4000).abs() <= 1);
    }
}
