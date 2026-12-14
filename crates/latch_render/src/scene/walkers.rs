use super::*;
use crate::walking::{Event, Pose, Terrain, Travel, Walker};
use latch_core::{Body, LevelBox};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Walkers {
    terrain: Terrain,
    scratch: Vec<LevelBox>,
    tracks: BTreeMap<Key, Track>,
    events: Vec<(Key, Event)>,
    high_water: Option<u64>,
}

#[derive(Default)]
struct Track {
    actor: Walker,
    entity: Option<Entity>,
    tick: Option<u64>,
    height: f64,
    shift: [f32; 2],
    returning: bool,
    colour: Option<u32>,
    bottom: Option<DVec3>,
}

impl Scene {
    /// Draw a procedural figure at the given body. Specify hip-to-ankle
    /// length in metres. No attachments, skeleton or motion clips needed.
    pub fn walker(&mut self, key: Key, leg_length: f64, colour: u32) -> Result<(), InvalidSize> {
        self.walking.tracks.insert(
            key,
            Track {
                actor: Walker::with_legs(leg_length)?,
                colour: Some(colour),
                ..Default::default()
            },
        );
        Ok(())
    }

    /// Disable synthetic beats and weight shift for a plain shape.
    pub fn weight_shift(&mut self, key: Key, enabled: bool) {
        self.walking.tracks.entry(key).or_default().actor.still = !enabled;
    }

    /// Consume once after capturing all catch-up ticks. Restores discard
    /// invalidated pending events and suppress already presented ticks.
    pub fn footfalls(&mut self) -> impl Iterator<Item = (Key, Event)> + '_ {
        self.walking.events.drain(..)
    }

    pub fn walking_pose(&self, key: Key, alpha: f64) -> Option<Pose> {
        let track = self.walking.tracks.get(&key)?;
        track.entity?;
        track.actor.frame(&self.walking.terrain, alpha).pose
    }

    pub(super) fn capture_walkers(&mut self, state: &Simulation, reset: bool, same_tick: bool) {
        let tick = state.tick_number();
        let w = &mut self.walking;
        for key in self
            .follow
            .into_iter()
            .chain(self.items.iter().filter_map(|it| it.key))
        {
            if state.get::<Body>(key).is_some() {
                w.tracks.entry(key).or_default();
            }
        }
        if w.tracks.is_empty() {
            return;
        }
        let edited = w.terrain.refresh(state, &mut w.scratch);
        if reset || edited {
            w.events.clear();
        }
        let replay = w.high_water.is_some_and(|n| tick <= n);
        w.high_water = Some(w.high_water.unwrap_or(0).max(tick));
        for (&key, t) in &mut w.tracks {
            if same_tick && t.tick == Some(tick) && !edited {
                continue;
            }
            t.tick = Some(tick);
            let (Some(pos), Some(body)) = (state.get::<Position>(key), state.get::<Body>(key))
            else {
                t.entity = None;
                t.bottom = None;
                continue;
            };
            let entity = state.local_entity(key);
            let (_, half) = body.dimensions();
            let bottom = xyz(pos) - DVec3::Y * half;
            let warp = t.returning
                || t.entity != entity
                || edited
                || self.teleports.contains(&key)
                || t.bottom.is_some_and(|p| p.distance(bottom) > 0.6);
            let travel = if warp {
                Travel::Warp
            } else if reset {
                Travel::Correction
            } else if body.is_supported() {
                Travel::Supported
            } else {
                Travel::Air
            };
            t.returning = state
                .get::<FallReturn>(key)
                .is_some_and(|rule| rule.pending(pos));
            t.entity = entity;
            t.bottom = Some(bottom);
            if let Some(event) = t.actor.advance(&w.terrain, bottom, travel) {
                if !replay {
                    w.events.push((key, event));
                }
            }
            let exact = xyz(pos).y;
            let frame = t.actor.current();
            let (height, body_y) = if body.is_supported() && !warp {
                (
                    (self.supported_height)(frame.eye_base.y + half, exact),
                    (self.supported_height)(frame.body_base.y + half, exact),
                )
            } else {
                (exact, exact)
            };
            t.height = height;
            let shift = (body_y - height) as f32;
            t.shift = if reset || warp {
                [shift; 2]
            } else {
                [t.shift[1], shift]
            };
        }
        // A game which never consumes sounds still has bounded storage.
        if w.events.len() > w.tracks.len() * 16 {
            w.events.drain(..w.events.len() - w.tracks.len() * 16);
        }
    }
}

impl Walkers {
    pub(super) fn height(&self, key: Key) -> Option<f64> {
        self.tracks
            .get(&key)
            .filter(|t| t.entity.is_some())
            .map(|t| t.height)
    }
    pub(super) fn shift(&self, key: Key, alpha: f32) -> f32 {
        let Some(t) = self.tracks.get(&key).filter(|t| t.entity.is_some()) else {
            return 0.;
        };
        t.shift[0] + alpha * (t.shift[1] - t.shift[0])
    }
    pub(super) fn draw(&self, alpha: f64, mut draw: impl FnMut(Vec3, Quat, Shape)) {
        for track in self.tracks.values().filter(|t| t.entity.is_some()) {
            let Some(colour) = track.colour else {
                continue;
            };
            let Some(pose) = track.actor.frame(&self.terrain, alpha).pose else {
                continue;
            };
            let l = pose.length as f32;
            let hips = pose.hips.as_vec3();
            let forward = pose.forward.as_vec3();
            let yaw = Quat::from_rotation_y(forward.x.atan2(forward.z));
            let dark = 0x213248;
            draw(
                hips + Vec3::Y * 0.265 * l,
                yaw,
                Shape::capsule(0.206 * l, 0.69 * l, colour),
            );
            draw(
                hips + Vec3::Y * 0.775 * l,
                yaw,
                Shape::sphere(0.18 * l, 0xffcd92),
            );
            draw(
                hips + (Vec3::Y * 0.79 + forward * 0.15) * l,
                yaw,
                Shape::cuboid((0.24 * l, 0.075 * l, 0.08 * l), dark),
            );
            for leg in pose.legs {
                let ankle = leg.foot + DVec3::Y * 0.065 * pose.length;
                for (a, b, r, c) in [
                    (leg.hip, leg.knee, 0.085, dark),
                    (leg.knee, ankle, 0.065, colour),
                ] {
                    let d = (b - a).as_vec3();
                    draw(
                        ((a + b) * 0.5).as_vec3(),
                        Quat::from_rotation_arc(Vec3::Y, d.normalize()),
                        Shape::capsule(r * l, d.length() + 2. * r * l, c),
                    );
                }
                draw(
                    leg.foot.as_vec3() + leg.normal.as_vec3() * 0.052 * l,
                    Quat::from_rotation_arc(Vec3::Y, leg.normal.as_vec3())
                        * Quat::from_rotation_y(leg.heading.x.atan2(leg.heading.z) as f32),
                    Shape::cuboid((0.135 * l, 0.104 * l, 0.208 * l), dark),
                );
            }
        }
    }
}
