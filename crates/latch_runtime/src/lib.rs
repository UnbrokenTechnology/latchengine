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
pub use latch_core::{game::Axis, Body, Game, Ground, Key, LevelBox, Position, Velocity};
pub use latch_render::camera::{Camera, Lighting};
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

fn walking_step(input: Actions, speed: i32) -> (i32, i32) {
    let (x, z) = (i64::from(input.move_x), i64::from(input.move_z));
    // Round length up before division so even a quantized diagonal stays inside the speed limit.
    let norm = 1 + ((x * x + z * z).max(127 * 127) * 1_000_000 - 1).isqrt();
    let step = |v| (v * i64::from(speed) * 1000 / norm) as i32;
    (step(x), step(z))
}

#[test]
fn every_recorded_direction_respects_the_speed_limit() {
    for x in i8::MIN..=i8::MAX {
        for z in i8::MIN..=i8::MAX {
            let (dx, dz) = walking_step(Actions::walking(x, z), 4000);
            assert!(dx * dx + dz * dz <= 4000 * 4000);
        }
    }
    assert_eq!(walking_step(Actions::walking(127, 0), 4000), (4000, 0));
}

/// The scene is presentation state. Only the game is saved and replayed.
pub struct Room {
    pub game: Game,
    pub scene: Scene,
    pub controls: Controls,
    walker: Option<Key>,
}

impl Room {
    pub fn new(width_metres: f64, height_metres: f64, depth_metres: f64) -> Result<Self> {
        let scene = Scene::new(width_metres, height_metres, depth_metres)?;
        let limit = Position::metres(
            (width_metres * 0.5 - PLAYER_RADIUS).max(0.),
            0.,
            (depth_metres * 0.5 - PLAYER_RADIUS).max(0.),
        )?;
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
                    // Normalize again after quantization, including for remote commands.
                    let (dx, dz) = walking_step(*input, speed);
                    p.x = p.x.saturating_add(dx).clamp(-limit.x, limit.x);
                    p.z = p.z.saturating_add(dz).clamp(-limit.z, limit.z);
                }
                Ok(())
            });
        let schedule = Schedule::build(vec![latch_core::level::movement(), walk])?;
        Ok(Self {
            game: Game::from_simulation(Simulation::new(schedule, 0)),
            scene,
            controls: Controls::default(),
            walker: None,
        })
    }

    /// Constrain simulation and look straight down the locked axis.
    pub fn lock_axis(&mut self, axis: Axis) {
        self.game.lock_axis(axis);
        self.scene.orthographic(axis);
    }

    pub fn place(&mut self, (x, y, z): (f64, f64, f64), shape: Shape) -> Result<()> {
        self.scene.place(Position::metres(x, y, z)?, shape)?;
        Ok(())
    }

    pub fn attach(&mut self, key: Key, (x, y, z): (f64, f64, f64), shape: Shape) -> Result<()> {
        self.scene.attach(key, Position::metres(x, y, z)?, shape)?;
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
        let key = self.controlled_player()?;
        self.show_player(key, colour)?;
        Ok(key)
    }

    /// Start with controls and camera only, for a custom set of attached solids.
    pub fn controlled_player(&mut self) -> Result<Key> {
        let key = Key(1);
        self.game.spawn(
            key,
            EntityBuilder::new()
                .with(Position::default())
                .with(Actions::default()),
        )?;
        self.scene.follow(key);
        self.walker = Some(key);
        Ok(key)
    }

    fn show_player(&mut self, key: Key, colour: u32) -> Result<()> {
        ensure!(
            self.game.get::<Position>(key).is_some(),
            "player {key:?} needs a Position"
        );
        self.attach(
            key,
            (0., 0.55, 0.),
            Shape::capsule(PLAYER_RADIUS as f32, 1.1, colour),
        )?;
        self.attach(
            key,
            (0., 0.75, 0.25),
            Shape::cuboid((0.39, 0.16, 0.13), 0x193049),
        )?;
        self.scene.face_motion(key);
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
        let heading = self.scene.camera.heading();
        self.game.advance_with_input(
            elapsed,
            |_, commands| {
                if let Some(key) = self.walker {
                    let actions = self.controls.tick(heading);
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
        scene: Scene::new(12., 4.5, 12.)?,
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
        self.room
            .controls
            .orbit(&mut self.room.scene.camera, elapsed.as_secs_f32().min(0.1));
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
                    .with_title("Latch • Sky Orchard")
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
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left | winit::event::MouseButton::Right,
                ..
            } => self.room.controls.drag(state.is_pressed()),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self
                    .preview
                    .as_ref()
                    .map_or(1., |v| v.window.scale_factor());
                self.room.controls.mouse(
                    position.x / scale,
                    position.y / scale,
                    &mut self.room.scene.camera,
                );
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
