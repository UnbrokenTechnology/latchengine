//! cargo run --release --example footstep_cost
//! Two scenes sample the same 10,000 movers in alternating order. Measure
//! cue dispatch separately from pose generation and offline audio rendering.
use latch_audio::Mixer;
use latch_core::{scheduler::Simulation, Body};
use latch_runtime::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

#[derive(Clone)]
struct Sink(Rc<RefCell<Mixer>>, Rc<Cell<usize>>);
impl Output for Sink {
    fn play(&mut self, sound: Play) -> bool {
        assert_eq!(sound.priority, Priority::Detail);
        self.1.set(self.1.get() + 1);
        self.0.borrow_mut().play(sound)
    }
}
struct View {
    scene: Scene,
    cues: Cues,
    mixer: Sink,
    samples: Vec<[f64; 3]>,
}
impl View {
    fn new(enabled: bool) -> Result<Self> {
        let mut scene = Scene::new(160., 15., 160.)?;
        for actor in 0..10_000 {
            scene.walker(Key(actor), 0.91, 0xffad26)?;
        }
        scene.follow(Key(5050));
        let mut cues = Cues::default();
        if !enabled {
            cues.silence::<Footfall>();
        }
        let mixer = Sink(Rc::new(RefCell::new(Mixer::new(48_000))), Rc::default());
        cues.output(mixer.clone());
        Ok(Self {
            scene,
            cues,
            mixer,
            samples: Vec::with_capacity(300),
        })
    }
    fn sample(&mut self, state: &Simulation) {
        let start = Instant::now();
        self.scene.capture(state);
        let captured = Instant::now();
        self.cues.present(state, &mut self.scene);
        let queued = Instant::now();
        let mut mixer = self.mixer.0.borrow_mut();
        for _ in 0..768 {
            std::hint::black_box(mixer.next_frame());
        }
        let mixed = Instant::now();
        if state.tick_number() > 60 {
            self.samples.push(
                [captured - start, queued - captured, mixed - queued]
                    .map(|time| time.as_secs_f64() * 1e6),
            );
        }
    }
}
fn main() -> Result<()> {
    let mut game = Game::new();
    game.spawn_box(
        Key(10_000),
        LevelBox::meters([0., -0.1, 0.], [150., 0.2, 150.])?,
    )?;
    let body = Body::capsule(0.3, 1.8)?;
    for actor in 0..10_000 {
        let x = (actor % 100) as f64 - 50.;
        let z = (actor / 100) as f64 - 50.;
        game.spawn_body(Key(actor), Position::meters(x, 0.9, z)?, body)?;
        game.input(
            Key(actor),
            Velocity::meters_per_second(1.2 + (actor % 13) as f64 * 0.05, 0., 0.)?,
        );
    }
    let mut views = [View::new(false)?, View::new(true)?];
    for tick in 0..360 {
        game.step()?;
        for pass in 0..2 {
            views[(pass + tick) % 2].sample(game.simulation());
        }
    }
    let starts = views[1].mixer.1.get();
    assert!(starts > 0 && starts <= 360 + 72);
    println!("step starts incl warm-up {starts}");
    for (index, name) in ["capture", "dispatch", "mix"].iter().enumerate() {
        for view in &views {
            let mut times: Vec<_> = view.samples.iter().map(|sample| sample[index]).collect();
            times.sort_by(f64::total_cmp);
            println!(
                "{name} steps={} mean {:.3} median {:.3} p99 {:.3} us",
                view.cues.enabled::<Footfall>(),
                times.iter().sum::<f64>() / 300.,
                times[149],
                times[296]
            );
        }
    }
    Ok(())
}
