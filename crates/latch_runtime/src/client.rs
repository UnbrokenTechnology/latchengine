//! Presentation observes completed ticks. Only local sources see camera yaw.
use crate::{app, Devices, Game, Key, Position, Result, Scene, Shape, Sources};
use latch_core::scheduler::Simulation;
use std::time::Duration;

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
        self.scene.place(Position::metres(x, y, z)?, shape)?;
        Ok(())
    }
    pub fn attach(&mut self, key: Key, (x, y, z): (f64, f64, f64), shape: Shape) -> Result<()> {
        self.scene.attach(key, Position::metres(x, y, z)?, shape)?;
        Ok(())
    }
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
    pub fn run(self) -> Result<()> {
        app::launch(self, None, None).map(|_| ())
    }
    pub fn replay_windowed(self, ticks: usize) -> Result<Vec<u64>> {
        anyhow::ensure!(ticks > 0, "a recording needs at least one tick");
        app::launch(self, Some(ticks), None)
    }
    /// Feed a fixed display cadence to a real window, independent of monitor refresh.
    pub fn replay_windowed_at(self, ticks: usize, hz: u32) -> Result<Vec<u64>> {
        anyhow::ensure!(
            ticks > 0 && hz >= 16,
            "expected a nonempty replay and at least 16 Hz"
        );
        app::launch(self, Some(ticks), Some(hz))
    }
}
