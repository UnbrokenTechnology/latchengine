//! Presentation observes completed ticks. Only local sources see camera yaw.
use crate::{app, Authority, Devices, Game, Key, Player, Position, Result, Scene, Shape, Sources};
use latch_core::scheduler::Simulation;
use latch_net::transport::{ClientEnd, ServerEnd};
use std::time::Duration;

/// A game and everything needed to play it, before it runs.
pub struct Client {
    pub game: Game,
    pub sources: Sources,
    pub devices: Devices,
    pub scene: Scene,
    pub cues: crate::Cues,
    pub title: String,
}
impl Client {
    pub fn new(game: Game, mut scene: Scene) -> Self {
        crate::cues::pickup_shapes(&mut scene);
        Self {
            game,
            scene,
            sources: Sources::default(),
            devices: Devices::default(),
            cues: Default::default(),
            title: "Latch".into(),
        }
    }
    pub fn place(&mut self, (x, y, z): (f64, f64, f64), shape: Shape) -> Result<()> {
        self.scene.place(Position::meters(x, y, z)?, shape)?;
        Ok(())
    }
    pub fn attach(&mut self, key: Key, (x, y, z): (f64, f64, f64), shape: Shape) -> Result<()> {
        self.scene.attach(key, Position::meters(x, y, z)?, shape)?;
        Ok(())
    }
    /// Step the game in the caller's loop, without a server: for tests and
    /// tools that own their clock.
    pub fn advance(
        &mut self,
        elapsed: Duration,
        mut observe: impl FnMut(u64, &Simulation),
    ) -> Result<()> {
        self.cues.observe(self.game.simulation(), &mut self.scene);
        self.scene.capture(self.game.simulation());
        let heading = self.scene.camera.heading();
        self.sources.advance(
            &mut self.game,
            elapsed,
            || self.devices.publish(heading),
            |id, state| {
                self.scene.capture(state);
                self.cues.present(state, &mut self.scene);
                observe(id, state);
            },
        )?;
        Ok(())
    }
    /// Take the client apart into the game with its sources, for a
    /// [`Server`](crate::Server), and the [`Player`] that shows it. They
    /// share nothing but the connection. Devices added to the player later
    /// have no seat on the server.
    pub fn split(
        self,
        server: impl ServerEnd + 'static,
        client: impl ClientEnd + 'static,
    ) -> (Authority, Player) {
        let seats = self.devices.serve();
        (
            Authority::new(self.game, self.sources, seats, server),
            Player::new(self.devices, self.scene, self.cues, self.title, client),
        )
    }
    /// Play in a window. The game runs on a server thread of its own; the
    /// window is a client of that server.
    pub fn run(self) -> Result<()> {
        app::play(self, None).map(|_| ())
    }
    /// Run this many ticks on the server and return the hash of every state
    /// the window's client showed.
    pub fn replay_windowed(self, ticks: usize) -> Result<Vec<u64>> {
        anyhow::ensure!(ticks > 0, "a recording needs at least one tick");
        app::play(self, Some(ticks))
    }
    /// Feed a fixed display cadence to a real window, independent of monitor
    /// refresh. This time is virtual, so the game steps in the window's loop
    /// (as with [`advance`](Self::advance)), not on a server.
    pub fn replay_windowed_at(self, ticks: usize, hz: u32) -> Result<Vec<u64>> {
        anyhow::ensure!(
            ticks > 0 && hz >= 16,
            "expected a nonempty replay and at least 16 Hz"
        );
        app::replay_at(self, ticks, hz)
    }
}
