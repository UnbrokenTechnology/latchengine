//! A convenience assembly. Games can also build a Client directly.
use crate::{walking_game, Axis, Client, Controls, Key, Position, Result, Scene, Shape, Walker};

pub struct Room {
    pub client: Client,
    next_key: u64,
}
impl Room {
    pub fn new(width: f64, height: f64, depth: f64) -> Result<Self> {
        Ok(Self {
            client: Client::new(
                walking_game(width, depth)?,
                Scene::new(width, height, depth)?,
            ),
            next_key: 1,
        })
    }

    pub fn lock_axis(&mut self, axis: Axis) {
        self.client.game.lock_axis(axis);
        self.client.scene.orthographic(axis);
    }
    pub fn place(&mut self, p: (f64, f64, f64), shape: Shape) -> Result<()> {
        self.client.place(p, shape)
    }
    /// Spawn a custom local character and follow the first player.
    pub fn controlled_player(&mut self) -> Result<Key> {
        while self.client.game.simulation().contains(Key(self.next_key)) {
            self.next_key += 1;
        }
        let key = Key(self.next_key);
        self.next_key += 1;
        self.client
            .game
            .spawn(key, Walker::default().at(Position::default()))?;
        if !self.client.devices.has_players() {
            self.client.scene.follow(key);
        }
        let local = self.client.devices.add(Controls::default());
        self.client.sources.possess(key, local);
        Ok(key)
    }
    pub fn walking_player(&mut self, colour: u32) -> Result<Key> {
        let key = self.controlled_player()?;
        let radius = Walker::default().radius() as f32 / latch_core::units::UNITS_PER_METRE as f32;
        self.client
            .attach(key, (0., 0.55, 0.), Shape::capsule(radius, 1.1, colour))?;
        self.client.attach(
            key,
            (0., 0.75, 0.25),
            Shape::cuboid((0.39, 0.16, 0.13), 0x193049),
        )?;
        self.client.scene.face_motion(key);
        Ok(key)
    }
    pub fn run(self) -> Result<()> {
        self.client.run()
    }
}
