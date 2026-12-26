//! Convert successful plants into a bounded set of local responses.
use crate::{Cue, Cues, Event, Key, Landed, Position, Scene, Tone};
use latch_core::{scheduler::Simulation, units::UNITS_PER_METER};
use latch_render::walking::Event as Beat;

const EARSHOT_METERS: f64 = 8.;
const OTHER_STEP_INTERVAL: u64 = 5;

/// A sole reached support in the drawn pose. Coordinates are world meters.
#[derive(Clone, Copy, Debug)]
pub struct Footfall {
    pub actor: Key,
    pub foot: usize,
    pub point: [f64; 3],
    pub tick: u64,
}
impl Event for Footfall {
    const KIND: &'static str = "latch.view.footfall";
}

pub(crate) fn step_sound(step: &Footfall) -> Cue {
    let variation = Key::derive(step.actor, step.tick, step.foot as u64).0;
    let pitch = 148 + 34 * (step.foot % 2) as u16 + (variation % 31) as u16;
    let duration = 52 + ((variation >> 8) % 18) as u16;
    let mut cue = Cue::sound(Tone::new(pitch, pitch / 3, duration));
    cue.strength = 0.22 + ((variation >> 16) % 7) as f32 * 0.01;
    cue
}

#[derive(Default)]
pub(crate) struct Footsteps {
    next_other: u64,
}
impl Cues {
    /// Drain once per completed tick. One beat per walker is possible, with
    /// Landed taking precedence over Contact in the walker itself.
    pub(crate) fn footsteps(&mut self, state: &Simulation, scene: &mut Scene) {
        if !self.enabled::<Footfall>() {
            drop(scene.footfalls());
            return;
        }
        let tick = state.tick_number().saturating_sub(1);
        let followed = scene.followed();
        let listener = followed
            .and_then(|key| state.get::<Position>(key))
            .unwrap_or_default();
        let listener = [listener.x, listener.y, listener.z]
            .map(|axis| f64::from(axis) / f64::from(UNITS_PER_METER));
        let mut own = None;
        let mut nearest: Option<(f64, Footfall)> = None;
        for (actor, beat) in scene.footfalls() {
            let Beat::Contact { foot, point } = beat else {
                continue;
            };
            let step = Footfall {
                actor,
                foot,
                point: point.to_array(),
                tick,
            };
            if Some(actor) == followed {
                own = Some(step);
            } else if tick >= self.steps.next_other {
                let distance = point.distance_squared(listener.into());
                if distance <= EARSHOT_METERS * EARSHOT_METERS
                    && nearest.is_none_or(|(best, other)| (distance, actor) < (best, other.actor))
                {
                    nearest = Some((distance, step));
                }
            }
        }
        for step in own.into_iter().chain(nearest.map(|(_, step)| step)) {
            // Also respect custom controllers reporting a landing this tick.
            if state
                .events()
                .iter()
                .any(|event| event.id.entity == step.actor && event.id.kind == Landed::KIND)
            {
                continue;
            }
            self.local(state, scene, step.actor, 0, step);
            if Some(step.actor) != followed {
                self.steps.next_other = tick + OTHER_STEP_INTERVAL;
            }
        }
    }
}
