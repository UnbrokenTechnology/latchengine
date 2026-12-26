//! A convenience assembly. Games can also build a Client directly.
use crate::{
    Axis, CharacterSettings, Client, Controls, Game, Key, LevelBox, Position, Result, Scene, Shape,
};

pub struct Room {
    pub client: Client,
    next_key: u64,
}
impl Room {
    pub fn new(width: f64, height: f64, depth: f64) -> Result<Self> {
        Ok(Self {
            client: Client::new(Game::new(), Scene::new(width, height, depth)?),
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
    /// Add a solid, visible box. The position is its center in meters.
    pub fn platform(
        &mut self,
        (x, y, z): (f64, f64, f64),
        (w, h, d): (f64, f64, f64),
        color: u32,
    ) -> Result<()> {
        let key = self.key();
        self.client
            .game
            .spawn_box(key, LevelBox::meters([x, y, z], [w, h, d])?)?;
        self.place(
            (x, y, z),
            Shape::cuboid((w as f32, h as f32, d as f32), color),
        )
    }
    fn key(&mut self) -> Key {
        while self.client.game.simulation().contains(Key(self.next_key)) {
            self.next_key += 1;
        }
        let key = Key(self.next_key);
        self.next_key += 1;
        key
    }
    /// Spawn with feet at the origin and follow the first player.
    pub fn controlled_player(&mut self) -> Result<Key> {
        let settings = CharacterSettings::default();
        self.controlled_player_at(Position::meters(0., settings.height / 2., 0.)?, settings)
    }
    pub fn controlled_player_at(
        &mut self,
        center: Position,
        settings: CharacterSettings,
    ) -> Result<Key> {
        let key = self.key();
        self.client
            .game
            .spawn(key, settings.at(center)?.with(crate::Score::default()))?;
        Ok(self.control(key))
    }
    fn control(&mut self, key: Key) -> Key {
        if !self.client.devices.has_players() {
            self.client.scene.follow(key);
        }
        let local = self.client.devices.add(Controls::default());
        self.client.sources.possess(key, local);
        key
    }
    pub fn walking_player(&mut self, color: u32) -> Result<Key> {
        let key = self.controlled_player()?;
        self.client.scene.walker(key, 0.91, color)?;
        Ok(key)
    }
    pub fn run(self) -> Result<()> {
        self.client.run()
    }
}
