//! A local game and its presentation. The game owns all rules.
mod controls;
mod preview;
pub use controls::Controls;
pub use gilrs::Button;
use latch_core::{
    ecs::EntityBuilder,
    scheduler::{Schedule, Simulation, System},
};
pub use latch_services::input::{Action, Actions};
pub use winit::keyboard::KeyCode;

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

const PLAYER_RADIUS: f64 = 0.32;

/// The scene is presentation state. Only the game is saved and replayed.
pub struct Room {
    pub game: Game,
    pub scene: Scene,
    pub controls: Controls,
    walker: Option<Key>,
}

impl Room {
    pub fn new(width_metres: f64, height_metres: f64) -> Result<Self> {
        let scene = Scene::new(width_metres, height_metres)?;
        let limit = Position::metres((width_metres * 0.5 - PLAYER_RADIUS).max(0.), 0., 0.)?.x;
        let speed = Velocity::metres_per_second(2.5, 0., 0.)?.x;
        let walk = System::new("walk")
            .reads::<Actions>()
            .writes::<Position>()
            .each(move |rows| {
                for (p, input) in rows
                    .write::<Position>()?
                    .iter_mut()
                    .zip(rows.read::<Actions>()?)
                {
                    let dx = i32::from(input.move_x) * speed;
                    let step = (dx + 63 * dx.signum()) / 127;
                    p.x = p.x.saturating_add(step).clamp(-limit, limit);
                }
                Ok(())
            });
        let schedule = Schedule::build(vec![latch_core::game::movement(), walk])?;
        Ok(Self {
            game: Game::from_simulation(Simulation::new(schedule, 0)),
            scene,
            controls: Controls::default(),
            walker: None,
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

    /// An idle player with default keyboard and controller bindings.
    pub fn walking_player(&mut self, colour: u32) -> Result<Key> {
        let key = Key(1);
        self.game.spawn(
            key,
            EntityBuilder::new()
                .with(Position::default())
                .with(Actions::default()),
        )?;
        self.show_player(key, colour)?;
        self.walker = Some(key);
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
                radius: PLAYER_RADIUS,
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
        self.game.advance_with_input(
            elapsed,
            |_, commands| {
                if let Some(key) = self.walker {
                    let actions = self.controls.tick();
                    // Explicit replay commands take priority over a live sample.
                    if !commands.contains::<Actions>(key) {
                        commands.set(key, actions);
                    }
                }
            },
            |id, state| {
                self.scene.capture(state);
                observe(id, state);
            },
        )?;
        Ok(())
    }

    pub fn run(self) -> Result<()> {
        launch(self, None, None).map(|_| ())
    }

    /// Like run, with one action record per completed tick, starting at the next tick.
    pub fn run_recorded(self) -> Result<Vec<Actions>> {
        ensure!(
            self.walker.is_some(),
            "recording actions requires a walking player"
        );
        let mut recording = Vec::new();
        launch(self, None, Some(&mut recording))?;
        Ok(recording)
    }

    pub fn replay_windowed(self, ticks: usize) -> Result<Vec<u64>> {
        ensure!(ticks > 0, "a recording needs at least one tick");
        launch(self, Some(ticks), None)
    }
}

fn default_room(game: Game, player: Key) -> Result<Room> {
    let mut room = Room {
        game,
        scene: Scene::new(12., 4.5)?,
        controls: Controls::default(),
        walker: None,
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

fn launch(
    room: Room,
    limit: Option<usize>,
    recording: Option<&mut Vec<Actions>>,
) -> Result<Vec<u64>> {
    let pads = if room.walker.is_some() && limit.is_none() {
        gilrs::GilrsBuilder::new()
            .with_default_filters(false) // Controls owns the dead zone.
            .build()
            .map_err(|err| eprintln!("Gamepad input unavailable: {err}"))
            .ok()
    } else {
        None
    };
    let mut app = App {
        recording,
        pads,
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

struct App<'a> {
    recording: Option<&'a mut Vec<Actions>>,
    pads: Option<gilrs::Gilrs>,
    room: Room,
    preview: Option<Preview>,
    last: Instant,
    limit: Option<usize>,
    hashes: Vec<u64>,
    error: Option<anyhow::Error>,
}

impl App<'_> {
    fn advance(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if let Some(pads) = &mut self.pads {
            self.room.controls.poll(pads);
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.last);
        self.last = now;
        let walker = self.room.walker;
        self.room.advance(elapsed, |_, state| {
            if let (Some(records), Some(key)) = (&mut self.recording, walker) {
                records.push(state.get::<Actions>(key).unwrap_or_default());
            }
            if self.limit.is_some_and(|limit| self.hashes.len() < limit) {
                self.hashes.push(state.state_hash());
            }
        })?;
        if self.limit == Some(self.hashes.len()) {
            events.exit();
        }
        Ok(())
    }

    fn frame(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if self.preview.is_none() {
            return Ok(());
        }
        self.advance(events)?;
        if let Some(view) = &mut self.preview {
            view.draw(&self.room.scene, self.room.game.interpolation_alpha())?;
        }
        Ok(())
    }
}

impl ApplicationHandler for App<'_> {
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        // A 30 Hz display must not be the only clock for a 16 ms action.
        if self.room.walker.is_none() || self.preview.is_none() || events.exiting() {
            return;
        }
        if self.last.elapsed() >= self.room.game.time_until_tick() {
            if let Err(err) = self.advance(events) {
                self.error = Some(err);
                events.exit();
                return;
            }
        }
        events.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
            self.last + self.room.game.time_until_tick(),
        ));
    }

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
                self.room.controls.focus(view.window.has_focus());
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
        self.room.controls.focus(false);
        self.preview = None;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Focused(focused) => {
                if let Some(pads) = &mut self.pads {
                    self.room.controls.poll(pads);
                }
                self.room.controls.focus(focused);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat && self.limit.is_none() => {
                if let winit::keyboard::PhysicalKey::Code(key) = event.physical_key {
                    self.room.controls.key(key, event.state.is_pressed());
                }
            }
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
