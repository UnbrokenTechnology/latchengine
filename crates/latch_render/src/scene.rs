//! Presentation only. Shapes and camera history never enter simulation hashes.
use glam::DVec2;
use latch_core::{ecs::Entity, scheduler::Simulation, units::UNITS_PER_METRE, Key, Position};

/// Sizes are in metres. Colours are opaque sRGB 0xRRGGBB. Draw in insertion order.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    Rectangle {
        width: f64,
        height: f64,
        colour: u32,
    },
    Circle {
        radius: f64,
        colour: u32,
    },
}

#[derive(Debug, thiserror::Error)]
#[error(
    "room and shape dimensions must be finite, at least 0.00001 metres and within the world range"
)]
pub struct InvalidSize;

fn size(width: f64, height: f64) -> Result<DVec2, InvalidSize> {
    let v = DVec2::new(width, height);
    if !v.is_finite()
        || v.min_element() < 1. / f64::from(UNITS_PER_METRE)
        || v.max_element() > f64::from(u32::MAX) / f64::from(UNITS_PER_METRE)
    {
        return Err(InvalidSize);
    }
    Ok(v)
}

fn xy(p: Position) -> DVec2 {
    DVec2::new(f64::from(p.x), f64::from(p.y)) / f64::from(UNITS_PER_METRE)
}

#[derive(Default, Clone, Copy)]
struct Motion {
    entity: Option<Entity>,
    previous: DVec2,
    current: DVec2,
}

impl Motion {
    fn sample(&mut self, state: &Simulation, key: Key, reset: bool) -> bool {
        let Some(p) = state.get::<Position>(key) else {
            *self = Self::default();
            return true;
        };
        let entity = state.local_entity(key);
        let next = xy(p);
        let continuous = !reset && entity == self.entity;
        self.previous = if continuous { self.current } else { next };
        self.current = next;
        self.entity = entity;
        !continuous
    }

    fn at(self, alpha: f64) -> DVec2 {
        self.previous.lerp(self.current, alpha)
    }
}

struct Item {
    key: Option<Key>,
    offset: DVec2,
    motion: Motion,
    half: DVec2,
    colour_kind: [u8; 4],
}

/// One camera, one ordered list of artwork. The origin is the room centre.
/// The default view is eight metres wide, shrunk to fit small rooms.
pub struct Scene {
    bounds: DVec2,
    half_view: DVec2,
    items: Vec<Item>,
    follow: Option<Key>,
    target: Motion,
    camera: Motion,
    sampled: Option<u64>,
    sampled_items: usize,
    restores: u64,
    teleports: Vec<Key>,
}

impl Scene {
    pub fn new(width: f64, height: f64) -> Result<Self, InvalidSize> {
        let bounds = size(width, height)? * 0.5;
        let aspect = DVec2::new(16., 9.);
        let half_view = aspect * (bounds / aspect).min_element().min(0.25);
        Ok(Self {
            bounds,
            half_view,
            items: Vec::new(),
            follow: None,
            target: Motion::default(),
            camera: Motion::default(),
            sampled: None,
            sampled_items: 0,
            restores: 0,
            teleports: Vec::new(),
        })
    }

    pub fn follow(&mut self, key: Key) {
        self.follow = Some(key);
        self.target = Motion::default();
    }

    pub fn place(&mut self, centre: Position, shape: Shape) -> Result<(), InvalidSize> {
        self.add(None, centre, shape)
    }

    /// Attach artwork to an entity. A missing entity stays hidden until spawn.
    pub fn attach(&mut self, key: Key, offset: Position, shape: Shape) -> Result<(), InvalidSize> {
        self.add(Some(key), offset, shape)
    }

    fn add(&mut self, key: Option<Key>, offset: Position, shape: Shape) -> Result<(), InvalidSize> {
        let (half, colour, kind) = match shape {
            Shape::Rectangle {
                width,
                height,
                colour,
            } => (size(width, height)? * 0.5, colour, 0),
            Shape::Circle { radius, colour } => {
                (size(radius * 2., radius * 2.)? * 0.5, colour, 255)
            }
        };
        let [_, r, g, b] = colour.to_be_bytes();
        self.items.push(Item {
            key,
            offset: xy(offset),
            motion: Motion::default(),
            half,
            colour_kind: [r, g, b, kind],
        });
        Ok(())
    }

    /// Snap this entity and its following camera on the next tick.
    /// Mark the view separately from the simulation command that moves it.
    pub fn mark_teleport(&mut self, key: Key) {
        self.teleports.push(key);
    }

    /// Capture each completed tick, including intermediate catch-up steps.
    pub fn capture(&mut self, state: &Simulation) {
        let tick = state.tick_number();
        if self.restores != state.restore_count() {
            self.restores = state.restore_count();
            self.teleports.clear();
            self.sampled = None;
        }
        let same_tick = self.sampled == Some(tick);
        let start = if same_tick { self.sampled_items } else { 0 };
        let reset = self.sampled.is_none();
        self.sampled_items = self.items.len();
        self.sampled = Some(tick);
        for item in &mut self.items[start..] {
            if let Some(key) = item.key {
                item.motion
                    .sample(state, key, reset || self.teleports.contains(&key));
            }
        }
        let snap = self.follow.is_some_and(|key| {
            (!same_tick || self.target.entity.is_none())
                && self
                    .target
                    .sample(state, key, reset || self.teleports.contains(&key))
        });
        if !same_tick && !reset {
            self.teleports.clear();
        }
        if self.target.entity.is_some() && (!same_tick || snap) {
            let limit = (self.bounds - self.half_view).max(DVec2::ZERO);
            let goal = self.target.current.clamp(-limit, limit);
            let old = self.camera.current;
            // Tick-based easing has the same response at every display rate.
            self.camera.previous = if snap { goal } else { old };
            self.camera.current = if snap { goal } else { old.lerp(goal, 0.2) };
        }
    }

    pub(crate) fn visible(&self, alpha: f32, output: &mut Vec<Instance>) {
        output.clear();
        let alpha = f64::from(alpha.clamp(0., 1.));
        let camera = self.camera.at(alpha);
        for item in &self.items {
            if item.key.is_some() && item.motion.entity.is_none() {
                continue;
            }
            let delta = item.offset + item.motion.at(alpha) - camera;
            // Inclusive AABBs keep partially visible circles and tangencies.
            if delta
                .abs()
                .cmpgt(self.half_view + item.half + DVec2::splat(1e-10))
                .any()
            {
                continue;
            }
            let centre = delta / self.half_view;
            let half = item.half / self.half_view;
            output.push(Instance {
                rect: [
                    centre.x as f32,
                    centre.y as f32,
                    half.x as f32,
                    half.y as f32,
                ],
                colour_kind: item.colour_kind,
            });
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Instance {
    pub rect: [f32; 4],
    pub colour_kind: [u8; 4],
}

#[cfg(test)]
mod tests {
    use super::*;
    use latch_core::{
        ecs::EntityBuilder,
        scheduler::{Schedule, TickInputs},
        Game, Velocity,
    };

    const DOT: Shape = Shape::Circle {
        radius: 0.25,
        colour: 0x102030,
    };

    #[test]
    fn interpolate_motion_but_snap_warps_and_clamp_the_camera() {
        let mut game = Game::new();
        let key = Key(1);
        game.spawn_mover(key, Velocity::metres_per_second(2.5, 0., 0.).unwrap())
            .unwrap();
        let mut scene = Scene::new(12., 4.5).unwrap();
        scene.attach(key, Position::default(), DOT).unwrap();
        scene.follow(key);
        scene.capture(game.simulation());
        game.step().unwrap();
        scene.capture(game.simulation());
        scene.attach(key, Position::default(), DOT).unwrap();
        scene.capture(game.simulation());
        assert_eq!(scene.items[0].motion.at(0.5).x, 0.02);
        assert!((scene.camera.at(0.5).x - 0.004).abs() < 1e-10);
        for x in [5., -5.] {
            scene.mark_teleport(key);
            game.input(key, Position::metres(x, 0., 0.).unwrap());
            game.step().unwrap();
            scene.capture(game.simulation());
            assert_eq!(scene.camera.at(0.).x, x.signum() * 2.);
            assert_eq!(scene.items[0].motion.at(0.).x, x + 0.04);
        }
    }

    #[test]
    fn wall_corrections_slide_and_stop_without_snapping() {
        let mut game = Game::new();
        let key = Key(1);
        let mut scene = Scene::new(12., 4.5).unwrap();
        scene.attach(key, Position::default(), DOT).unwrap();
        game.spawn_mover(key, Velocity::new(4000, 0, 0)).unwrap();
        scene.capture(game.simulation());
        // A wall limits x to 2 cm despite a requested 4 cm displacement.
        for (y, mid_y) in [(0, 0.), (4000, 0.02), (8000, 0.06)] {
            game.input(key, Position { x: -2000, y, z: 0 });
            game.step().unwrap();
            scene.capture(game.simulation());
            assert_eq!(
                scene.items[0].motion.at(0.5),
                DVec2::new(if y == 0 { 0.01 } else { 0.02 }, mid_y)
            );
        }
    }

    #[test]
    fn position_only_steps_short_teleport_and_same_tick_restore() {
        let key = Key(42);
        let mut scene = Scene::new(12., 4.5).unwrap();
        let mut game = Game::new();
        game.spawn(key, EntityBuilder::new().with(Position::default()))
            .unwrap();
        scene.attach(key, Position::default(), DOT).unwrap();
        scene.capture(game.simulation());
        for (i, x) in [1., 2., 3., 11.].into_iter().enumerate() {
            game.inputs_at(i as u64)
                .unwrap()
                .set(key, Position::metres(x, 0., 0.).unwrap());
        }
        game.advance_with(std::time::Duration::from_millis(64), |_, state| {
            scene.capture(state)
        })
        .unwrap();
        assert_eq!(scene.items[0].motion.at(0.5).x, 7.);
        let saved = game.simulation().save();
        let hash = game.simulation().state_hash();
        game.restore(&saved).unwrap();
        scene.capture(game.simulation());
        assert_eq!(scene.items[0].motion.at(0.).x, 11.);
        assert_eq!(hash, game.simulation().state_hash());
        game.input(key, Position::metres(11.03, 0., 0.).unwrap());
        scene.mark_teleport(key);
        game.step().unwrap();
        scene.capture(game.simulation());
        assert_eq!(scene.items[0].motion.at(0.).x, 11.03);
    }

    #[test]
    fn replacing_a_key_even_one_velocity_step_away_starts_fresh() {
        let key = Key(2);
        let mut sim = Simulation::new(
            Schedule::build(vec![latch_core::game::movement()]).unwrap(),
            0,
        );
        let mover = || {
            EntityBuilder::new()
                .with(Position::default())
                .with(Velocity::new(4000, 0, 0))
        };
        let mut scene = Scene::new(12., 4.5).unwrap();
        scene.attach(key, Position::default(), DOT).unwrap();
        sim.spawn(key, mover()).unwrap();
        scene.capture(&sim);
        sim.despawn(key).unwrap();
        sim.spawn(key, mover()).unwrap();
        sim.tick(&TickInputs::default()).unwrap();
        scene.capture(&sim);
        assert_eq!(scene.items[0].motion.at(0.).x, 0.04);
    }

    #[test]
    fn cull_only_fully_hidden_shapes() {
        let mut scene = Scene::new(12., 4.5).unwrap();
        for x in [-4.25, 4.2, 4.25001] {
            scene
                .place(Position::metres(x, 0., 0.).unwrap(), DOT)
                .unwrap();
        }
        scene
            .place(
                Position::metres(0., -2.3, 0.).unwrap(),
                Shape::Rectangle {
                    width: 1.,
                    height: 0.2,
                    colour: 0,
                },
            )
            .unwrap();
        scene.attach(Key(99), Position::default(), DOT).unwrap();
        let mut visible = vec![];
        scene.visible(0., &mut visible);
        assert_eq!(visible.len(), 3);
        assert_eq!(visible[0].colour_kind, [16, 32, 48, 255]);
        assert_eq!(visible[2].colour_kind, [0; 4]);
    }
}
