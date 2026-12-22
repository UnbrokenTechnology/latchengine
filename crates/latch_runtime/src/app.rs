//! The window: it draws, collects devices and never decides game state.
use crate::{preview::Preview, Authority, Client, Devices, Player, Result, Scene, Server};
use anyhow::{ensure, Context};
use latch_core::time::{MAX_TICKS_PER_FRAME, TICK_DURATION};
use latch_net::in_process;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

/// Something arrived from the server.
struct Arrived;

/// Play through a server on its own thread; with a limit, for that many
/// ticks, and return the hashes of the states shown.
pub(crate) fn play(client: Client, limit: Option<usize>) -> Result<Vec<u64>> {
    // A recording must show every tick, however slow the window is.
    let states = limit.map_or(in_process::STATES_WAITING, |ticks| ticks + 1);
    let (server_end, client_end) = in_process::pair_holding(states);
    let first = client.game.next_tick();
    let (authority, mut player) = client.split(server_end, client_end);
    player.every_state = limit.is_some();
    let events = EventLoop::with_user_event().build()?;
    let proxy = events.create_proxy();
    player.wake_with(move || {
        // Fails only when the loop has ended.
        let _ = proxy.send_event(Arrived);
    });
    let host = Host::Served(Box::new(Served {
        authority: Some(authority),
        server: None,
        player,
        first,
    }));
    let mut app = App::new(host, limit);
    events.run_app(&mut app)?;
    let Host::Served(served) = app.host else {
        unreachable!("the host does not change")
    };
    // Join the server first: its error explains a lost connection.
    if let Some(server) = served.server {
        let end = server.stop()?;
        println!(
            "{} ticks, {:?}, {} slipped, {} goals refused",
            end.authority.game.next_tick(),
            end.authority.game.timing(),
            end.slipped,
            end.authority.refused(),
        );
    }
    if let Some(error) = app.error {
        return Err(error);
    }
    finish(app.hashes, limit)
}

/// Replay in the window's own loop, with `hz` frames per virtual second.
pub(crate) fn replay_at(client: Client, ticks: usize, hz: u32) -> Result<Vec<u64>> {
    let mut app = App::new(
        Host::Local {
            client: Box::new(client),
            hz,
            frame: 0,
        },
        Some(ticks),
    );
    EventLoop::with_user_event().build()?.run_app(&mut app)?;
    if let Some(error) = app.error {
        return Err(error);
    }
    finish(app.hashes, Some(ticks))
}

fn finish(hashes: Vec<u64>, limit: Option<usize>) -> Result<Vec<u64>> {
    ensure!(
        limit.is_none_or(|count| hashes.len() == count),
        "window replay showed the wrong number of ticks"
    );
    Ok(hashes)
}

/// Where the game shown in the window runs.
enum Host {
    Served(Box<Served>),
    Local {
        client: Box<Client>,
        hz: u32,
        frame: u64,
    },
}

struct Served {
    /// The game until the window is ready; then the server has it.
    authority: Option<Authority>,
    server: Option<Server>,
    player: Player,
    first: u64,
}

impl Host {
    fn parts(&mut self) -> (&mut Devices, &mut Scene) {
        match self {
            Host::Served(served) => (&mut served.player.devices, &mut served.player.scene),
            Host::Local { client, .. } => (&mut client.devices, &mut client.scene),
        }
    }
    fn devices(&mut self) -> &mut Devices {
        self.parts().0
    }
    fn title(&self) -> &str {
        match self {
            Host::Served(served) => &served.player.title,
            Host::Local { client, .. } => &client.title,
        }
    }
}

struct App {
    pads: Option<gilrs::Gilrs>,
    host: Host,
    preview: Option<Preview>,
    last: Instant,
    limit: Option<usize>,
    hashes: Vec<u64>,
    error: Option<anyhow::Error>,
}

impl App {
    fn new(mut host: Host, limit: Option<usize>) -> Self {
        let pads = if host.devices().has_players() && limit.is_none() {
            gilrs::GilrsBuilder::new()
                .with_default_filters(false) // Controls owns the dead zone.
                .build()
                .map_err(|err| eprintln!("Gamepad input unavailable: {err}"))
                .ok()
        } else {
            None
        };
        match &mut host {
            Host::Served(served) => served.player.cues.open(),
            Host::Local { client, .. } => client.cues.open(),
        }
        Self {
            pads,
            host,
            preview: None,
            last: Instant::now(),
            limit,
            hashes: Vec::new(),
            error: None,
        }
    }

    /// Exit on an error, and keep the first one.
    fn check(&mut self, events: &ActiveEventLoop, result: Result<()>) {
        if let Err(err) = result {
            self.error.get_or_insert(err);
            events.exit();
        }
    }

    fn advance(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if events.exiting() {
            return Ok(());
        }
        if let Some(pads) = &mut self.pads {
            self.host.devices().poll(pads);
        }
        let now = Instant::now();
        let elapsed = now.duration_since(std::mem::replace(&mut self.last, now));
        let (devices, scene) = self.host.parts();
        devices.orbit(&mut scene.camera, elapsed.as_secs_f32().min(0.1));
        let (hashes, limit) = (&mut self.hashes, self.limit);
        match &mut self.host {
            Host::Served(served) => {
                let first = served.first;
                served.player.update(now, |state| {
                    // The first state shown is that before any tick.
                    if limit.is_some() && state.tick_number() > first {
                        hashes.push(state.state_hash());
                    }
                })?;
                if !served.player.is_connected() {
                    ensure!(limit.is_some(), "the server ended");
                    events.exit();
                }
            }
            Host::Local { client, hz, frame } => {
                let nanos = |frame: u64| frame * 1_000_000_000 / u64::from(*hz);
                *frame += 1;
                let elapsed = Duration::from_nanos(nanos(*frame) - nanos(*frame - 1));
                // A replay may end halfway through a catch-up frame. Never
                // run an unobserved tick.
                let remaining = limit.unwrap_or(usize::MAX) - hashes.len();
                if remaining == 0 {
                    return Ok(());
                }
                let steps = remaining.min(MAX_TICKS_PER_FRAME as usize) as u32;
                let elapsed =
                    elapsed.min(client.game.time_until_tick() + TICK_DURATION * (steps - 1));
                client.advance(elapsed, |_, state| hashes.push(state.state_hash()))?;
                if hashes.len() >= limit.unwrap_or(usize::MAX) {
                    events.exit();
                }
            }
        }
        Ok(())
    }

    fn frame(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if self.preview.is_none() {
            return Ok(());
        }
        self.advance(events)?;
        let (scene, alpha) = match &self.host {
            Host::Served(served) => (&served.player.scene, served.player.alpha(Instant::now())),
            Host::Local { client, .. } => (&client.scene, client.game.interpolation_alpha()),
        };
        if let Some(view) = &mut self.preview {
            view.draw(scene, alpha)?;
        }
        Ok(())
    }

    fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let window = events.create_window(
            Window::default_attributes()
                .with_title(self.host.title())
                .with_inner_size(winit::dpi::LogicalSize::new(800, 450)),
        )?;
        let view = pollster::block_on(Preview::new(Arc::new(window)))?;
        self.host.devices().focus(view.window.has_focus());
        self.last = Instant::now();
        // The game begins when there is something to see it with. From then
        // on it runs, window or not.
        if let Host::Served(served) = &mut self.host {
            if let Some(authority) = served.authority.take() {
                let server = match self.limit {
                    Some(ticks) => Server::start_for(authority, ticks as u64),
                    None => Server::start(authority),
                };
                served.server = Some(server.context("starting the game's server")?);
            }
        }
        view.window.request_redraw();
        self.preview = Some(view);
        Ok(())
    }
}

impl ApplicationHandler<Arrived> for App {
    /// A 30 Hz display must not be the only clock for a 16 ms action: every
    /// tick of the server is answered when it comes.
    fn user_event(&mut self, events: &ActiveEventLoop, _: Arrived) {
        let result = self.advance(events);
        self.check(events, result);
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.preview.is_none() {
            let result = self.open(events);
            self.check(events, result);
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.host.devices().focus(false);
        self.preview = None;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Focused(focused) => {
                if let Some(pads) = &mut self.pads {
                    self.host.devices().poll(pads);
                }
                self.host.devices().focus(focused);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat && self.limit.is_none() => {
                if let winit::keyboard::PhysicalKey::Code(key) = event.physical_key {
                    self.host.devices().key(key, event.state.is_pressed());
                }
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left | winit::event::MouseButton::Right,
                ..
            } => self.host.devices().drag(state.is_pressed()),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self
                    .preview
                    .as_ref()
                    .map_or(1., |v| v.window.scale_factor());
                let (devices, scene) = self.host.parts();
                devices.mouse(position.x / scale, position.y / scale, &mut scene.camera);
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
                let result = self.frame(events);
                self.check(events, result);
            }
            _ => {}
        }
    }
}
