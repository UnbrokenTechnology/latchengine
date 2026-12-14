use crate::{preview::Preview, Client, Result};
use anyhow::ensure;
use latch_core::time::{MAX_TICKS_PER_FRAME, TICK_DURATION};
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

pub(crate) fn launch(
    mut client: Client,
    limit: Option<usize>,
    cadence: Option<u32>,
) -> Result<Vec<u64>> {
    let pads = if client.devices.has_players() && limit.is_none() {
        gilrs::GilrsBuilder::new()
            .with_default_filters(false) // Controls owns the dead zone.
            .build()
            .map_err(|err| eprintln!("Gamepad input unavailable: {err}"))
            .ok()
    } else {
        None
    };
    client.cues.open();
    let start_tick = client.game.next_tick();
    let mut app = App {
        pads,
        client,
        limit,
        cadence,
        frame: 0,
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
            app.hashes.len() == count && app.client.game.next_tick() - start_tick == count as u64,
            "window replay ran the wrong number of ticks"
        );
    }
    println!(
        "{} ticks, {:?}",
        app.client.game.next_tick(),
        app.client.game.timing()
    );
    Ok(app.hashes)
}

struct App {
    pads: Option<gilrs::Gilrs>,
    client: Client,
    preview: Option<Preview>,
    last: Instant,
    limit: Option<usize>,
    hashes: Vec<u64>,
    cadence: Option<u32>,
    frame: u64,
    error: Option<anyhow::Error>,
}

impl App {
    fn advance(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if let Some(pads) = &mut self.pads {
            self.client.devices.poll(pads);
        }
        let now = Instant::now();
        let elapsed = if let Some(hz) = self.cadence {
            let nanos = |frame: u64| frame * 1_000_000_000 / u64::from(hz);
            self.frame += 1;
            std::time::Duration::from_nanos(nanos(self.frame) - nanos(self.frame - 1))
        } else {
            now.duration_since(self.last)
        };
        // A replay may end halfway through a catch-up frame. A redraw can
        // also arrive after exit was requested. Never run an unobserved tick.
        let elapsed = if let Some(count) = self.limit {
            let remaining = count.saturating_sub(self.hashes.len());
            if remaining == 0 {
                return Ok(());
            }
            let steps = remaining.min(MAX_TICKS_PER_FRAME as usize) as u32;
            elapsed.min(self.client.game.time_until_tick() + TICK_DURATION * (steps - 1))
        } else {
            elapsed
        };
        self.last = now;
        self.client.devices.orbit(
            &mut self.client.scene.camera,
            elapsed.as_secs_f32().min(0.1),
        );
        self.client.advance(elapsed, |_, state| {
            if self.limit.is_some() {
                self.hashes.push(state.state_hash());
            }
        })?;
        if self.limit.is_some_and(|limit| self.hashes.len() >= limit) {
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
            view.draw(&self.client.scene, self.client.game.interpolation_alpha())?;
        }
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        // A 30 Hz display must not be the only clock for a 16 ms action.
        if self.cadence.is_some() || self.preview.is_none() || events.exiting() {
            return;
        }
        if self.last.elapsed() >= self.client.game.time_until_tick() {
            if let Err(err) = self.advance(events) {
                self.error = Some(err);
                events.exit();
                return;
            }
        }
        events.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
            self.last + self.client.game.time_until_tick(),
        ));
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.preview.is_some() {
            return;
        }
        let create = || -> Result<Preview> {
            let window = events.create_window(
                Window::default_attributes()
                    .with_title(&self.client.title)
                    .with_inner_size(winit::dpi::LogicalSize::new(800, 450)),
            )?;
            pollster::block_on(Preview::new(Arc::new(window)))
        };
        match create() {
            Ok(view) => {
                self.client.devices.focus(view.window.has_focus());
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
        self.client.devices.focus(false);
        self.preview = None;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Focused(focused) => {
                if let Some(pads) = &mut self.pads {
                    self.client.devices.poll(pads);
                }
                self.client.devices.focus(focused);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat && self.limit.is_none() => {
                if let winit::keyboard::PhysicalKey::Code(key) = event.physical_key {
                    self.client.devices.key(key, event.state.is_pressed());
                }
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left | winit::event::MouseButton::Right,
                ..
            } => self.client.devices.drag(state.is_pressed()),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self
                    .preview
                    .as_ref()
                    .map_or(1., |v| v.window.scale_factor());
                self.client.devices.mouse(
                    position.x / scale,
                    position.y / scale,
                    &mut self.client.scene.camera,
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
