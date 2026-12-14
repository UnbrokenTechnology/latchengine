//! A convenience assembly. Games can also build a Client directly.
use crate::{
    walking_game, Axis, CharacterSettings, Client, Controls, Game, Key, LevelBox, Position, Result,
    Scene, Shape, Walker,
};

pub struct Room {
    pub client: Client,
    flat: bool,
    next_key: u64,
}
impl Room {
    pub fn new(width: f64, height: f64, depth: f64) -> Result<Self> {
        Ok(Self {
            client: Client::new(Game::new(), Scene::new(width, height, depth)?),
            flat: false,
            next_key: 1,
        })
    }
    /// Bounded horizontal movement for games without level physics.
    pub fn flat(width: f64, height: f64, depth: f64) -> Result<Self> {
        Ok(Self {
            flat: true,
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
    /// Add a solid, visible box. The position is its centre in metres.
    pub fn platform(
        &mut self,
        (x, y, z): (f64, f64, f64),
        (w, h, d): (f64, f64, f64),
        colour: u32,
    ) -> Result<()> {
        anyhow::ensure!(!self.flat, "solid platforms require Room::new");
        let key = self.key();
        self.client
            .game
            .spawn_box(key, LevelBox::metres([x, y, z], [w, h, d])?)?;
        self.place(
            (x, y, z),
            Shape::cuboid((w as f32, h as f32, d as f32), colour),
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
        if self.flat {
            let key = self.key();
            self.client
                .game
                .spawn(key, Walker::default().at(Position::default()))?;
            return Ok(self.control(key));
        }
        let settings = CharacterSettings::default();
        self.controlled_player_at(Position::metres(0., settings.height / 2., 0.)?, settings)
    }
    pub fn controlled_player_at(
        &mut self,
        centre: Position,
        settings: CharacterSettings,
    ) -> Result<Key> {
        anyhow::ensure!(!self.flat, "characters require Room::new");
        let key = self.key();
        self.client.game.spawn(key, settings.at(centre)?)?;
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
    pub fn walking_player(&mut self, colour: u32) -> Result<Key> {
        let key = self.controlled_player()?;
        let settings = CharacterSettings::default();
        let (offset, height) = if self.flat {
            (0.55, 1.1)
        } else {
            (0., settings.height as f32)
        };
        self.client.attach(
            key,
            (0., offset, 0.),
            Shape::capsule(settings.radius as f32, height, colour),
        )?;
        self.client.attach(
            key,
            (0., offset + 0.2, 0.25),
            Shape::cuboid((0.39, 0.16, 0.13), 0x193049),
        )?;
        self.client.scene.face_motion(key);
        Ok(key)
    }
    pub fn run(self) -> Result<()> {
        self.client.run()
    }
}
