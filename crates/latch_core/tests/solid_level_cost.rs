//! cargo test --release -p latch_core --test solid_level_cost -- --ignored --nocapture
use latch_core::{ecs::EntityBuilder, Body, Game, Key, LevelBox, Position, Velocity};
use std::time::Instant;

#[test]
#[ignore = "timing comparison"]
fn compare() {
    for (balls, capsules) in [(10000, 0), (0, 100), (10000, 100)] {
        for scene in ["free", "empty", "distant", "contact"] {
            let mut game = Game::new();
            if scene != "empty" {
                let offset = if scene == "distant" { 1000. } else { 0. };
                for i in 0..1000 {
                    let center = [offset + 4. * (i % 40) as f64, -0.05, 4. * (i / 40) as f64];
                    game.spawn_box(Key(i), LevelBox::metres(center, [4., 0.1, 4.]).unwrap())
                        .unwrap();
                }
            }
            let v = Velocity::metres_per_second(1.5, 0., 0.).unwrap();
            for i in 0..balls + capsules {
                let h = if i < balls { 0.2 } else { 0.9 };
                let pos =
                    Position::metres(4. + (i % 120) as f64, h, 4. + (i / 120) as f64).unwrap();
                let entity = EntityBuilder::new().with(pos).with(v);
                let entity = if scene == "free" {
                    entity
                } else if i < balls {
                    entity.with(Body::sphere(h).unwrap())
                } else {
                    entity.with(Body::capsule(0.3, 2. * h).unwrap())
                };
                game.spawn(Key(i + 1000), entity).unwrap();
            }
            let mut times = Vec::new();
            for tick in 0..256 {
                let start = Instant::now();
                game.step().unwrap();
                if tick >= 56 {
                    times.push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            if scene == "contact" {
                assert!((0..balls + capsules).all(|i| game.ground(Key(i + 1000)).is_some()));
            }
            assert_eq!(
                game.get::<Position>(Key(1000)).unwrap().x,
                400_000 + 256 * v.x
            );
            times.sort_by(f64::total_cmp);
            println!(
                "cost {balls} {capsules} {scene} {:.4} {:.4} {:.4} {:.4}",
                times[99], times[189], times[197], times[199]
            );
        }
    }
}
