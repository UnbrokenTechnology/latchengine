//! A local game and its presentation. The game owns all rules.
mod preview;

use anyhow::ensure;
pub use anyhow::Result;
pub use latch_core::{Game, Key, Position, Velocity};
pub use latch_render::scene::{Scene, Shape};
use preview::Preview;
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

/// The scene is presentation state. Only the game is saved and replayed.
pub struct Room {
    pub game: Game,
    pub scene: Scene,
}

impl Room {
    pub fn new(width_metres: f64, height_metres: f64) -> Result<Self> {
        Ok(Self {
            game: Game::new(),
            scene: Scene::new(width_metres, height_metres)?,
        })
    }

    pub fn rectangle(
        &mut self,
        (x, y): (f64, f64),
        (width, height): (f64, f64),
        colour: u32,
    ) -> Result<()> {
        self.scene.place(
            Position::metres(x, y, 0.)?,
            Shape::Rectangle {
                width,
                height,
                colour,
            },
        )?;
        Ok(())
    }

    pub fn circle(&mut self, (x, y): (f64, f64), radius: f64, colour: u32) -> Result<()> {
        self.scene.place(
            Position::metres(x, y, 0.)?,
            Shape::Circle { radius, colour },
        )?;
        Ok(())
    }

    /// Spawn the first player at the origin and follow it automatically.
    pub fn player(&mut self, velocity: Velocity, colour: u32) -> Result<Key> {
        let key = Key(1);
        self.game.spawn_mover(key, velocity)?;
        self.show_player(key, colour)?;
        Ok(key)
    }

    fn show_player(&mut self, key: Key, colour: u32) -> Result<()> {
        ensure!(
            self.game.get::<Position>(key).is_some(),
            "player {key:?} needs a Position"
        );
        self.scene.attach(
            key,
            Position::default(),
            Shape::Circle {
                radius: 0.32,
                colour,
            },
        )?;
        self.scene.follow(key);
        Ok(())
    }

    /// Capture every intermediate pose, even on a multi-tick frame.
    pub fn advance(
        &mut self,
        elapsed: std::time::Duration,
        mut observe: impl FnMut(u64, &latch_core::scheduler::Simulation),
    ) -> Result<()> {
        self.scene.capture(self.game.simulation());
        self.game.advance_with(elapsed, |id, state| {
            self.scene.capture(state);
            observe(id, state);
        })?;
        Ok(())
    }

    pub fn run(self) -> Result<()> {
        launch(self, None).map(|_| ())
    }
    pub fn replay_windowed(self, ticks: usize) -> Result<Vec<u64>> {
        ensure!(ticks > 0, "a recording needs at least one tick");
        launch(self, Some(ticks))
    }
}

fn default_room(game: Game, player: Key) -> Result<Room> {
    let mut room = Room {
        game,
        scene: Scene::new(12., 4.5)?,
    };
    room.show_player(player, 0x37e8c6)?;
    Ok(room)
}

/// Show a single player with the default view.
pub fn run(game: Game, player: Key) -> Result<()> {
    default_room(game, player)?.run()
}
pub fn replay_windowed(game: Game, player: Key, ticks: usize) -> Result<Vec<u64>> {
    default_room(game, player)?.replay_windowed(ticks)
}

fn launch(room: Room, limit: Option<usize>) -> Result<Vec<u64>> {
    let mut app = App {
        room,
        limit,
        hashes: Vec::new(),
        preview: None,
        last: Instant::now(),
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    if let Some(error) = app.error {
        return Err(error);
    }
    if let Some(count) = limit {
        ensure!(
            app.hashes.len() == count,
            "window closed before replay finished"
        );
    }
    println!(
        "{} ticks, {:?}",
        app.room.game.next_tick(),
        app.room.game.timing()
    );
    Ok(app.hashes)
}

struct App {
    room: Room,
    preview: Option<Preview>,
    last: Instant,
    limit: Option<usize>,
    hashes: Vec<u64>,
    error: Option<anyhow::Error>,
}

impl App {
    fn frame(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some(view) = &mut self.preview else {
            return Ok(());
        };
        let now = Instant::now();
        let elapsed = now.duration_since(self.last);
        self.last = now;
        self.room.advance(elapsed, |_, state| {
            if self.limit.is_some_and(|limit| self.hashes.len() < limit) {
                self.hashes.push(state.state_hash());
            }
        })?;
        if self.limit == Some(self.hashes.len()) {
            events.exit();
        }
        view.draw(&self.room.scene, self.room.game.interpolation_alpha())?;
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.preview.is_some() {
            return;
        }
        let create = || -> Result<Preview> {
            let window = events.create_window(
                Window::default_attributes()
                    .with_title("Latch • First room")
                    .with_inner_size(winit::dpi::LogicalSize::new(800, 450)),
            )?;
            pollster::block_on(Preview::new(Arc::new(window)))
        };
        match create() {
            Ok(view) => {
                self.last = Instant::now();
                view.window.request_redraw();
                self.preview = Some(view);
            }
            Err(err) => {
                self.error = Some(err);
                events.exit();
            }
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.preview = None;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::Occluded(false) => {
                if let Some(view) = &mut self.preview {
                    view.reconfigure = true;
                    view.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(err) = self.frame(events) {
                    self.error = Some(err);
                    events.exit();
                }
            }
            _ => {}
        }
    }
}
