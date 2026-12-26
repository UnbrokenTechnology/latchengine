//! Time Scene::capture, including collection, excluding simulation and drawing.
use latch_core::{Body, Game, Key, LevelBox, Position, Velocity};
use latch_render::scene::Scene;
use std::time::Instant;

fn door(offset: f64) -> LevelBox {
    LevelBox::meters([-5., 1., offset], [0.2, 2., 1.]).unwrap()
}
fn main() {
    println!("characters,cold_ms,stable_us,moving_door_us");
    for count in [100, 1000, 10000] {
        let mut game = Game::new();
        let mut scene = Scene::new(600., 80., 600.).unwrap();
        for index in 0..9999 {
            let flight = index / 12;
            let step = index % 12;
            let (x, width, height) = match step {
                0 => (-1., 2., 0.),
                11 => (4., 2., 1.8),
                _ => (step as f64 * 0.3 - 0.15, 0.3, step as f64 * 0.18),
            };
            game.spawn_box(
                Key(index + 1),
                LevelBox::meters(
                    [
                        x + (flight % 30) as f64 * 9.,
                        height - 0.05,
                        (flight / 30) as f64 * 9.,
                    ],
                    [width, 0.1, 3.],
                )
                .unwrap(),
            )
            .unwrap();
        }
        game.spawn_box(Key(10000), door(0.)).unwrap();
        for index in 0..count {
            let key = Key(10001 + index);
            let flight = index % 833;
            game.spawn_body(
                key,
                Position::meters(
                    (flight % 30) as f64 * 9. - 1.,
                    0.9,
                    (flight / 30) as f64 * 9. + (index / 833) as f64 * 0.1,
                )
                .unwrap(),
                Body::capsule(0.3, 1.8).unwrap(),
            )
            .unwrap();
            scene.walker(key, 0.91, 0).unwrap();
            game.input(key, Velocity::meters_per_second(1.2, 0., 0.).unwrap());
        }
        scene.follow(Key(10001));
        let mut capture = |edit: Option<f64>| {
            if let Some(offset) = edit {
                game.input(Key(10000), door(offset));
            }
            game.step().unwrap();
            let start = Instant::now();
            scene.capture(game.simulation());
            start.elapsed().as_secs_f64() * 1e6
        };
        let cold = capture(None);
        let stable = (0..30).map(|_| capture(None)).sum::<f64>() / 30.;
        let moving = (1..=8)
            .map(|tick| capture(Some(tick as f64 * 0.01)))
            .sum::<f64>()
            / 8.;
        println!("{count},{:.2},{stable:.1},{moving:.1}", cold / 1000.);
    }
}
