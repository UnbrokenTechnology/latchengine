//! Minimal desktop preview for the first room. The host owns all game rules.
mod preview;

use anyhow::ensure;
pub use anyhow::Result;
pub use latch_core::{Game, Key, Position, Velocity};
use preview::Preview;
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

/// Show one moving player until the window closes. Call on the main thread.
pub fn run(game: Game, player: Key) -> Result<()> {
    launch(game, player, None).map(|_| ())
}

/// Play a bounded recording through the real window loop, collecting one hash
/// per tick. Only this verification mode pays for hashing the world.
pub fn replay_windowed(game: Game, player: Key, ticks: usize) -> Result<Vec<u64>> {
    ensure!(ticks > 0, "a recording needs at least one tick");
    launch(game, player, Some(ticks))
}

fn launch(game: Game, player: Key, limit: Option<usize>) -> Result<Vec<u64>> {
    ensure!(
        game.get::<Position>(player).is_some(),
        "player {player:?} needs a Position"
    );
    let mut app = App {
        game,
        player,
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
    println!("{} ticks, {:?}", app.game.next_tick(), app.game.timing());
    Ok(app.hashes)
}

struct App {
    game: Game,
    player: Key,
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
        if let Some(limit) = self.limit {
            // Use the same clock, including catch-up ticks. Only record the requested prefix.
            self.game.advance_with(elapsed, |_, state| {
                if self.hashes.len() < limit {
                    self.hashes.push(state.state_hash());
                }
            })?;
            if self.hashes.len() == limit {
                events.exit();
            }
        } else {
            self.game.advance(elapsed)?;
        }
        let pos = self
            .game
            .get::<Position>(self.player)
            .ok_or_else(|| anyhow::anyhow!("player left the preview"))?;
        view.draw(pos)?;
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
            WindowEvent::Resized(_) => {
                if let Some(view) = &self.preview {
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
