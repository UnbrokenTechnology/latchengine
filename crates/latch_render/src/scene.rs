//! World-space solids and presentation history. No camera values enter the simulation.
use crate::camera::{Camera, Frustum, Lighting};
use glam::{DVec3, Mat3, Quat, Vec3};
use latch_core::{
    character::{FallReturn, Motor},
    ecs::{Component, ComponentId, Entity},
    game::Axis,
    scheduler::Simulation,
    units::UNITS_PER_METRE,
    Body, Key, Position,
};

#[derive(Debug, thiserror::Error)]
#[error("dimensions must be positive finite metres within world range and rotation must be finite")]
pub struct InvalidSize;

#[derive(Clone, Copy, Debug)]
pub enum Primitive {
    Box,
    Sphere,
    Capsule,
    Cylinder,
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    kind: Primitive,
    size: Vec3,
    rotation: Quat,
    colour: u32,
    visible: Option<fn(&Simulation, Key) -> bool>,
    swing: Option<(f32, f32)>,
}
impl Shape {
    fn new(kind: Primitive, size: Vec3, colour: u32) -> Self {
        Self {
            kind,
            size,
            colour,
            rotation: Quat::IDENTITY,
            visible: None,
            swing: None,
        }
    }
    pub fn cuboid((x, y, z): (f32, f32, f32), colour: u32) -> Self {
        Self::new(Primitive::Box, Vec3::new(x, y, z), colour)
    }
    pub fn sphere(radius: f32, colour: u32) -> Self {
        Self::new(Primitive::Sphere, Vec3::splat(radius * 2.), colour)
    }
    /// Total height includes both hemispheres.
    pub fn capsule(radius: f32, height: f32, colour: u32) -> Self {
        Self::new(
            Primitive::Capsule,
            Vec3::new(2. * radius, height, 2. * radius),
            colour,
        )
    }
    pub fn cylinder(radius: f32, height: f32, colour: u32) -> Self {
        Self::new(
            Primitive::Cylinder,
            Vec3::new(2. * radius, height, 2. * radius),
            colour,
        )
    }
    /// Swing an attachment around a horizontal joint as its owner walks.
    /// Use opposite signs for opposite limbs. Distances are in metres.
    pub fn swing(mut self, joint_height: f32, degrees: f32) -> Self {
        self.swing = Some((joint_height, degrees.to_radians()));
        self
    }

    /// Show an attached shape only while its actor meets this condition.
    pub fn visible_when(mut self, test: fn(&Simulation, Key) -> bool) -> Self {
        self.visible = Some(test);
        self
    }

    /// Local pitch, yaw and roll in degrees.
    pub fn rotated(mut self, x: f32, y: f32, z: f32) -> Self {
        self.rotation = Quat::from_euler(
            glam::EulerRot::YXZ,
            y.to_radians(),
            x.to_radians(),
            z.to_radians(),
        );
        self
    }
}

fn xyz(p: Position) -> DVec3 {
    DVec3::new(p.x as f64, p.y as f64, p.z as f64) / f64::from(UNITS_PER_METRE)
}

/// Client-only height rule, applied to each supported sample.
/// Arguments are the previous and current simulation heights in metres.
/// Use a pure function so the camera and attached parts get the same result.
pub type HeightRule = fn(f64, f64) -> f64;

/// Two-sample moving average. Split the rise across two ticks, with only
/// half a tick of delay at steady speed and no residual drift on the landing.
pub fn smooth_steps(previous: f64, exact: f64) -> f64 {
    previous + (exact - previous) * 0.5
}

#[derive(Default, Clone, Copy)]
struct Motion {
    entity: Option<Entity>,
    previous: DVec3,
    current: DVec3,
    exact_y: f64,
    character: bool,
    supported: bool,
    returning: bool,
}

impl Motion {
    fn sample(&mut self, state: &Simulation, key: Key, reset: bool, height: HeightRule) -> bool {
        let Some(p) = state.get::<Position>(key) else {
            *self = Self::default();
            return true;
        };
        let entity = state.local_entity(key);
        let next = xyz(p);
        let continuous = !reset && !self.returning && entity == self.entity;
        self.character = state.get::<Motor>(key).is_some();
        let supported = self.character
            && state
                .get::<Body>(key)
                .is_some_and(|body| body.is_supported());
        self.returning = self.character
            && state
                .get::<FallReturn>(key)
                .is_some_and(|rule| rule.pending(p));
        self.previous = if continuous { self.current } else { next };
        self.current = next;
        if continuous && supported && self.supported {
            self.current.y = height(self.exact_y, next.y);
        }
        self.exact_y = next.y;
        self.supported = supported;
        self.entity = entity;
        !continuous
    }

    fn at(self, alpha: f64) -> DVec3 {
        self.previous.lerp(self.current, alpha)
    }
}

struct Item {
    key: Option<Key>,
    offset: Vec3,
    motion: Motion,
    shape: Shape,
}

pub struct Scene {
    pub hud: crate::text::Hud,
    pub camera: Camera,
    pub lighting: Lighting,
    /// Override with `|_, exact| exact` for unfiltered steps.
    pub supported_height: HeightRule,
    pub(crate) half: Vec3,
    items: Vec<Item>,
    patterns: Vec<(ComponentId, Vec3, Shape)>,
    repeated: Vec<Item>,
    follow: Option<Key>,
    target: Motion,
    centre: Motion,
    facing: Option<Key>,
    angles: [f32; 2],
    stride: f32,
    swing: [f32; 2],
    sampled: Option<u64>,
    sampled_items: usize,
    world_id: Option<(u64, u64)>,
    teleports: Vec<Key>,
}
impl Scene {
    pub fn new(width: f64, height: f64, depth: f64) -> Result<Self, InvalidSize> {
        let size = DVec3::new(width, height, depth);
        if !size.is_finite()
            || size.min_element() < 0.00001
            || size.max_element() > u32::MAX as f64 / UNITS_PER_METRE as f64
        {
            return Err(InvalidSize);
        }
        Ok(Self {
            camera: Camera::default(),
            hud: Default::default(),
            lighting: Lighting::default(),
            supported_height: smooth_steps,
            half: size.as_vec3() * 0.5,
            items: vec![],
            patterns: vec![],
            repeated: vec![],
            follow: None,
            target: Motion::default(),
            centre: Motion::default(),
            facing: None,
            angles: [0.; 2],
            stride: 0.,
            swing: [0.; 2],
            sampled: None,
            sampled_items: 0,
            world_id: None,
            teleports: vec![],
        })
    }
    /// Draw a stationary shape for each live entity with this component.
    /// The scene keeps the pattern across despawns and restores, never item keys.
    pub fn repeat_static<T: Component>(
        &mut self,
        offset: Position,
        shape: Shape,
    ) -> Result<(), InvalidSize> {
        self.add(None, offset, shape)?;
        let item = self.items.pop().unwrap();
        self.patterns.push((T::id(), item.offset, shape));
        self.sampled = None;
        Ok(())
    }
    fn capture_patterns(&mut self, state: &Simulation) {
        self.repeated.clear();
        let world = state.world();
        for &(component, offset, shape) in &self.patterns {
            for &id in world.archetypes_with(component) {
                let storage = world.storage(id).unwrap();
                let Ok(positions) = storage.column(Position::id()) else {
                    continue;
                };
                for page in 0..positions.page_count() {
                    for &position in positions
                        .slice_read_typed::<Position>(positions.page_range(page))
                        .unwrap()
                    {
                        self.repeated.push(Item {
                            key: None,
                            offset: xyz(position).as_vec3() + offset,
                            shape,
                            motion: Motion::default(),
                        });
                    }
                }
            }
        }
    }

    pub fn followed(&self) -> Option<Key> {
        self.follow
    }
    pub fn follow(&mut self, key: Key) {
        self.follow = Some(key);
        self.target = Motion::default();
    }
    pub fn face_motion(&mut self, key: Key) {
        self.facing = Some(key);
    }
    pub fn orthographic(&mut self, axis: Axis) {
        self.camera.plane = Some(axis);
    }
    pub fn place(&mut self, centre: Position, shape: Shape) -> Result<(), InvalidSize> {
        self.add(None, centre, shape)
    }
    pub fn attach(&mut self, key: Key, offset: Position, shape: Shape) -> Result<(), InvalidSize> {
        self.add(Some(key), offset, shape)
    }
    fn add(&mut self, key: Option<Key>, offset: Position, shape: Shape) -> Result<(), InvalidSize> {
        let size = shape.size;
        if !size.is_finite()
            || !shape.rotation.is_finite()
            || shape
                .swing
                .is_some_and(|(p, a)| !p.is_finite() || !a.is_finite())
            || size.min_element() < 0.00001
            || size.max_element() > 42950.
            || (matches!(shape.kind, Primitive::Capsule) && size.y < size.x)
        {
            return Err(InvalidSize);
        }
        self.items.push(Item {
            key,
            offset: xyz(offset).as_vec3(),
            motion: Motion::default(),
            shape,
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
        self.hud.refresh(state);
        let tick = state.tick_number();
        if self.world_id != Some(state.local_world_id()) {
            self.world_id = Some(state.local_world_id());
            self.teleports.clear();
            self.sampled = None;
        }
        let same_tick = self.sampled == Some(tick);
        if !same_tick {
            self.capture_patterns(state);
        }
        let start = if same_tick { self.sampled_items } else { 0 };
        let reset = self.sampled.is_none();
        self.sampled_items = self.items.len();
        self.sampled = Some(tick);
        for item in &mut self.items[start..] {
            if let Some(key) = item.key {
                if item.shape.visible.is_some_and(|show| !show(state, key)) {
                    item.motion = Motion::default();
                    continue;
                }
                item.motion.sample(
                    state,
                    key,
                    reset || self.teleports.contains(&key),
                    self.supported_height,
                );
            }
        }
        let snap = self.follow.is_some_and(|key| {
            (!same_tick || self.target.entity.is_none())
                && self.target.sample(
                    state,
                    key,
                    reset || self.teleports.contains(&key),
                    self.supported_height,
                )
        });
        if !same_tick && !reset {
            self.teleports.clear();
        }
        if self.target.entity.is_some() && (!same_tick || snap) {
            let mut goal = self.target.current;
            if let Some(axis) = self.camera.plane {
                let mut limit = self.half.as_dvec3();
                let (u, v, n) = match axis {
                    Axis::X => (2, 1, 0),
                    Axis::Y => (0, 2, 1),
                    Axis::Z => (0, 1, 2),
                };
                let h = 2.25f64.min(limit[v]).min(limit[u] * 9. / 16.);
                limit[u] -= h * 16. / 9.;
                limit[v] -= h;
                limit[n] = 0.;
                limit = limit.max(DVec3::ZERO);
                goal = goal.clamp(-limit, limit);
            }
            let old = self.centre.current;
            self.centre.previous = if snap { goal } else { old };
            self.centre.current = self.centre.previous.lerp(goal, 0.2);
            // Follow the same height once. A second filter would trail the
            // actor up steps and keep drifting on a jump or real fall.
            if self.target.character {
                self.centre.current.y = goal.y;
            }
            if snap {
                self.angles = [0.; 2];
                self.stride = 0.;
                self.swing = [0.; 2];
            }
            let delta = (self.target.current - self.target.previous).as_vec3();
            self.angles[0] = self.angles[1].rem_euclid(std::f32::consts::TAU);
            self.angles[1] = self.angles[0];
            self.swing[0] = self.swing[1];
            let distance = delta.x.hypot(delta.z);
            self.stride = (self.stride + distance * std::f32::consts::TAU / 1.24)
                .rem_euclid(std::f32::consts::TAU);
            self.swing[1] = if distance > 0. {
                self.stride.sin()
            } else {
                self.swing[0] * 0.68
            };
            if delta.x != 0. || delta.z != 0. {
                let angle = delta.x.atan2(delta.z) - self.angles[0];
                self.angles[1] += angle.sin().atan2(angle.cos()) * 0.32;
            }
        }
    }

    pub(crate) fn focus(&self, alpha: f32) -> Vec3 {
        self.centre.at(alpha as f64).as_vec3()
    }

    /// Extract once for both passes. An off-camera caster can still shadow a receiver.
    pub(crate) fn extract(
        &self,
        alpha: f32,
        view: &Frustum,
        light: &Frustum,
        bins: &mut [Vec<Instance>; 8],
    ) {
        for bin in bins.iter_mut() {
            bin.clear();
        }
        let yaw = self.angles[0] + (self.angles[1] - self.angles[0]) * alpha;
        let facing = Quat::from_rotation_y(yaw);
        let swing = self.swing[0] + (self.swing[1] - self.swing[0]) * alpha;
        for item in self.items.iter().chain(&self.repeated) {
            if item.key.is_some() && item.motion.entity.is_none() {
                continue;
            }
            let turn =
                if item.key.is_some() && item.key == self.facing && self.facing == self.follow {
                    facing
                } else {
                    Quat::IDENTITY
                };
            let shape = item.shape;
            let (offset, rotation) = if let Some((height, angle)) = shape
                .swing
                .filter(|_| item.key.is_some() && item.key == self.follow)
            {
                let pivot = Vec3::Y * height;
                let joint = Quat::from_rotation_x(swing * angle);
                (
                    pivot + joint * (item.offset - pivot),
                    turn * joint * shape.rotation,
                )
            } else {
                (item.offset, turn * shape.rotation)
            };
            let p = item.motion.at(alpha as f64).as_vec3() + turn * offset;
            let half = Mat3::from_quat(rotation).abs() * (shape.size * 0.5);
            let visible = view.sees(p, half);
            let caster = self.lighting.shadows && light.sees(p, half);
            if !visible && !caster {
                continue;
            }
            let [_, r, g, b] = shape.colour.to_be_bytes();
            let instance = Instance {
                position: p.to_array(),
                rotation: rotation.to_array(),
                size: shape.size.to_array(),
                colour: [
                    r,
                    g,
                    b,
                    if matches!(shape.kind, Primitive::Capsule) {
                        255
                    } else {
                        0
                    },
                ],
            };
            let i = shape.kind as usize;
            if visible {
                bins[i].push(instance);
            }
            if caster {
                bins[i + 4].push(instance);
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Instance {
    position: [f32; 3],
    rotation: [f32; 4],
    size: [f32; 3],
    colour: [u8; 4],
}
#[cfg(test)]
mod tests;
