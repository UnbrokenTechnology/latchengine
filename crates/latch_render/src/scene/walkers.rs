use super::*;
use crate::history::{PresentationHistory, Sample};
use crate::walking::{make_room, Event, Fit, Pose, Terrain, Travel, Walker, TURN_RATE};
use latch_core::Body;
use std::collections::{BTreeMap, HashMap, HashSet};

const DETAIL_RADIUS: f64 = 22.;
const FADE_TICKS: f64 = 10.;
const TELEPORT_DISTANCE: f64 = 0.6;

#[derive(Default)]
pub(super) struct Walkers {
    terrain: Terrain,
    figures: BTreeMap<Key, (Figure, f64, Fit)>,
    still: HashSet<Key>,
    tracks: HashMap<Key, Track>,
    /// Memory of walkers that went out of sight.
    unused: Vec<Box<Walker>>,
    events: Vec<(Key, Event)>,
    history: PresentationHistory,
}

#[derive(Default)]
struct Track {
    actor: Option<Box<Walker>>,
    entity: Option<Entity>,
    tick: Option<u64>,
    height: f64,
    shift: [f32; 2],
    returning: bool,
    bottom: [DVec3; 2],
    heading: [f64; 2],
    detail: [f64; 2],
}

impl Scene {
    /// Default look built with the same joints as custom figures.
    pub fn walker(&mut self, key: Key, leg_length: f64, colour: u32) -> Result<(), InvalidSize> {
        self.figure(key, Figure::mannequin(leg_length, colour))
    }

    /// Attach a complete look. Equal-length thigh and shin are assumed.
    pub fn figure(&mut self, key: Key, figure: Figure) -> Result<(), InvalidSize> {
        let length = figure.measure()?;
        Walker::with_legs(length)?;
        let fit = figure.fit(length)?;
        self.walking.figures.insert(key, (figure, length, fit));
        self.walking.tracks.remove(&key);
        Ok(())
    }

    pub fn weight_shift(&mut self, key: Key, enabled: bool) {
        if enabled {
            self.walking.still.remove(&key);
        } else {
            self.walking.still.insert(key);
        }
    }

    /// Consume once after capturing all catch-up ticks. Restores discard
    /// invalidated pending events and suppress already presented ticks.
    pub fn footfalls(&mut self) -> impl Iterator<Item = (Key, Event)> + '_ {
        self.walking.events.drain(..)
    }

    /// Start an independent playback even if it is close to the last tick.
    pub fn restart_footfalls(&mut self) {
        self.walking.history = Default::default();
        self.walking.events.clear();
    }

    pub fn walking_pose(&self, key: Key, alpha: f64) -> Option<Pose> {
        self.walking
            .pose(key, alpha, self.walking.figures.get(&key)?.1)
    }

    pub(super) fn capture_walkers(&mut self, state: &Simulation, reset: bool, same_tick: bool) {
        let tick = state.tick_number();
        let focus = self.focus(1.);
        let (matrix, eye) = self.camera.view(focus, 3., self.half);
        let view = Frustum::new(matrix);
        let walking = &mut self.walking;
        if reset {
            walking.events.clear();
            for track in walking.tracks.values_mut() {
                track.tick = None;
            }
        }
        let sample = walking.history.observe(state);
        if sample == Sample::Fresh {
            walking.tracks.clear();
        }
        let replay = sample == Sample::Replay;
        walking.terrain.refresh(state);
        let keys = self
            .follow
            .into_iter()
            .chain(walking.figures.keys().copied())
            .chain(self.items.iter().filter_map(|item| item.key));
        for key in keys {
            if walking
                .tracks
                .get(&key)
                .is_some_and(|track| track.tick == Some(tick))
            {
                continue;
            }
            let (Some(body), Some(position)) = (state.get::<Body>(key), state.get::<Position>(key))
            else {
                let gone = walking.tracks.remove(&key);
                walking.unused.extend(gone.and_then(|track| track.actor));
                continue;
            };
            make_room(&mut walking.tracks);
            let track = walking.tracks.entry(key).or_default();

            let entity = state.local_entity(key);
            let (_, half) = body.dimensions();
            let centre = xyz(position);
            let bottom = centre - DVec3::Y * half;
            let delta = bottom - track.bottom[1];
            let warp = track.returning
                || track.entity != entity
                || self.teleports.contains(&key)
                || delta.length() > TELEPORT_DISTANCE;
            let near = self.follow == Some(key)
                || (centre.distance_squared(eye.as_dvec3()) < DETAIL_RADIUS.powi(2)
                    && view.sees(centre.as_vec3(), Vec3::splat(half as f32 + 2.)));
            track.tick = Some(tick);
            track.entity = entity;
            track.bottom = if warp || reset {
                [bottom; 2]
            } else {
                [track.bottom[1], bottom]
            };
            let old = track.heading[1];
            let angle = delta.x.atan2(delta.z) - old;
            let yaw = if !warp && !reset && delta.x.hypot(delta.z) > 1e-6 {
                old + angle.sin().atan2(angle.cos()).clamp(-TURN_RATE, TURN_RATE)
            } else {
                old
            };
            track.heading = [old, yaw];
            let previous = track.detail[1];
            let change = if near { 1. } else { -1. };
            let detail = if warp {
                if near {
                    1.
                } else {
                    0.
                }
            } else {
                (previous + change / FADE_TICKS).clamp(0., 1.)
            };
            track.detail = if warp {
                [detail; 2]
            } else {
                [previous, detail]
            };
            track.height = centre.y;
            if detail == 0. && track.detail[0] == 0. {
                walking.unused.extend(track.actor.take());
                track.shift = [0.; 2];
                track.returning = false;
                continue;
            }
            track.returning = state
                .get::<FallReturn>(key)
                .is_some_and(|rule| rule.pending(position));
            let actor = track.actor.get_or_insert_with(|| {
                let actor = match walking.figures.get(&key) {
                    Some((_, length, fit)) => {
                        let mut actor = Walker::with_legs(*length).unwrap();
                        actor.fit(*fit);
                        actor
                    }
                    None => Walker::default(),
                };
                match walking.unused.pop() {
                    Some(mut memory) => {
                        *memory = actor;
                        memory
                    }
                    None => Box::new(actor),
                }
            });
            actor.still = walking.still.contains(&key);
            let travel = if warp {
                Travel::Warp
            } else if reset {
                Travel::Correction
            } else if body.is_supported() {
                Travel::Supported
            } else {
                Travel::Air
            };
            if let Some(event) = actor.advance(&walking.terrain, bottom, travel) {
                if !replay && near {
                    walking.events.push((key, event));
                }
            }
            let frame = actor.current();
            let mut shift = 0.;
            if body.is_supported() && !warp {
                let height = (self.supported_height)(frame.eye_base.y + half, centre.y);
                let body_height = (self.supported_height)(frame.body_base.y + half, centre.y);
                track.height += (height - centre.y) * detail;
                shift = ((body_height - height) * detail) as f32;
            }
            track.shift = if reset || warp {
                [shift; 2]
            } else {
                [track.shift[1], shift]
            };
        }
        if !same_tick {
            walking.tracks.retain(|_, track| {
                let keep = track.tick == Some(tick);
                if !keep {
                    walking.unused.extend(track.actor.take());
                }
                keep
            });
        }
        let limit = walking.tracks.len() * 16;
        if walking.events.len() > limit {
            walking.events.drain(..walking.events.len() - limit);
        }
    }
}

impl Walkers {
    pub(super) fn height(&self, key: Key) -> Option<f64> {
        self.tracks.get(&key).map(|track| track.height)
    }
    pub(super) fn shift(&self, key: Key, alpha: f32) -> f32 {
        self.tracks.get(&key).map_or(0., |track| {
            track.shift[0] + alpha * (track.shift[1] - track.shift[0])
        })
    }
    fn pose(&self, key: Key, alpha: f64, length: f64) -> Option<Pose> {
        let track = self.tracks.get(&key)?;
        let alpha = alpha.clamp(0., 1.);
        let blend = |values: [f64; 2]| values[0] + (values[1] - values[0]) * alpha;
        let detail = blend(track.detail);
        let full = track
            .actor
            .as_ref()
            .and_then(|actor| actor.frame(&self.terrain, alpha).pose);
        if detail >= 1. {
            return full;
        }
        let bottom = track.bottom[0].lerp(track.bottom[1], alpha);
        let simple = Pose::standing(
            bottom,
            blend(track.heading),
            length,
            self.figures.get(&key)?.2,
        );
        Some(full.map_or(simple, |pose| simple.interpolate(pose, detail)))
    }
    pub(super) fn draw(&self, alpha: f64, mut draw: impl FnMut(Vec3, Quat, Shape)) {
        for (&key, (figure, length, _)) in &self.figures {
            if let Some(pose) = self.pose(key, alpha, *length) {
                figure.draw(pose, &mut draw);
            }
        }
    }
}
