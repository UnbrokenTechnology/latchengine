//! A client's heard history belongs to one game session. It survives rollback.
use crate::{Client, Key, Position, Result, Shape};
use latch_audio::{Group, Output, Play, Tone, Volumes};
use latch_core::{
    events::{Event, EventId, Occurred},
    feedback::{Collected, Jumped, Landed, Pickup, Returned},
    scheduler::Simulation,
    units::UNITS_PER_METRE,
};
use latch_render::{
    scene::Scene,
    text::{Anchor, Label},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub struct Cue {
    pub sound: Option<Tone>,
    pub group: Group,
    pub strength: f32,
    pub text: Option<&'static str>,
}
impl Default for Cue {
    fn default() -> Self {
        Self {
            sound: None,
            group: Group::Effects,
            strength: 1.,
            text: None,
        }
    }
}
impl Cue {
    pub fn sound(tone: Tone) -> Self {
        Self {
            sound: Some(tone),
            ..Default::default()
        }
    }
    pub fn pickup() -> Self {
        Self::sound(Tone::PICKUP)
    }
    pub fn message(mut self, text: &'static str) -> Self {
        self.text = Some(text);
        self
    }
}

type Rule = Box<dyn Fn(&Occurred) -> Cue>;
pub struct Cues {
    rules: BTreeMap<&'static str, Rule>,
    heard: BTreeSet<EventId>,
    latest: u64,
    retired: Option<EventId>,
    output: Option<Box<dyn Output>>,
    pub volumes: Volumes,
}
impl Default for Cues {
    fn default() -> Self {
        let mut c = Self {
            rules: BTreeMap::new(),
            heard: BTreeSet::new(),
            latest: 0,
            retired: None,
            output: None,
            volumes: Volumes::default(),
        };
        c.on::<Collected>(|e| {
            Cue::pickup().message(if e.points == 1 { "+1" } else { "Collected" })
        });
        c.on::<Jumped>(|_| Cue::sound(Tone::JUMP));
        c.on::<Returned>(|_| Cue::sound(Tone::RETURN).message("Back at start"));
        c.on::<Landed>(|e| {
            let mut cue = Cue::sound(Tone::LAND);
            // A normal full-height jump is close to 7 m/s at contact.
            cue.strength = (e.metres_per_second() / 7.).clamp(0., 1.);
            cue
        });
        c
    }
}
impl Cues {
    pub fn on<E: Event>(&mut self, response: impl Fn(&E) -> Cue + 'static) {
        self.rules.insert(
            E::KIND,
            Box::new(move |e| response(e.get::<E>().expect("two event types share a kind"))),
        );
    }
    pub fn silence<E: Event>(&mut self) {
        self.rules.remove(E::KIND);
    }
    pub fn output(&mut self, output: impl Output + 'static) {
        self.output = Some(Box::new(output));
    }
    pub(crate) fn open(&mut self) {
        if self.output.is_none() {
            self.output(latch_audio::Device::open());
        }
    }

    // An ID below the eviction frontier can never become eligible again.
    fn first(&mut self, id: EventId) -> bool {
        if self.latest.saturating_sub(id.tick) > 8
            || self.retired.is_some_and(|old| id <= old)
            || !self.heard.insert(id)
        {
            return false;
        }
        if self.heard.len() > 16384 {
            self.retired = self.heard.pop_first();
        }
        true
    }

    /// Present after each completed tick. Late corrections have eight ticks
    /// of grace. Already played sound cannot be undone by a restore.
    pub fn present(&mut self, state: &Simulation, scene: &mut Scene) {
        self.latest = self.latest.max(state.tick_number().saturating_sub(1));
        if state.events().is_empty() {
            return;
        }
        let ear = scene
            .followed()
            .and_then(|k| state.get::<Position>(k))
            .unwrap_or_default();
        let (sin, cos) = scene.camera.heading().to_radians().sin_cos();
        for e in state.events() {
            if !self.rules.contains_key(e.id.kind) || !self.first(e.id) {
                continue;
            }
            let Some(rule) = self.rules.get(e.id.kind) else {
                continue;
            };
            let cue = rule(e);
            if let Some(text) = cue.text {
                scene.hud.message(text, state.tick_number());
            }
            if let (Some(output), Some(tone)) = (&mut self.output, cue.sound) {
                let p = state.get::<Position>(e.id.entity).unwrap_or(ear);
                let delta = [(p.x, ear.x), (p.y, ear.y), (p.z, ear.z)]
                    .map(|(a, b)| (a as f32 - b as f32) / UNITS_PER_METRE as f32);
                output.play(Play::spatial(
                    tone,
                    cue.group,
                    self.volumes,
                    cue.strength,
                    delta,
                    [cos, 0., -sin],
                ));
            }
        }
    }
}
impl Client {
    pub fn show_score(&mut self, player: Key) {
        self.scene
            .hud
            .labels
            .push(Label::bound(Anchor::TopLeft, "Score  ", move |state| {
                state.score(player)
            }));
    }

    /// Spawn one collectible and bind its visibility to the saved award.
    pub fn pickup(&mut self, player: Key, (x, y, z): (f64, f64, f64)) -> Result<Key> {
        let sim = self.game.simulation();
        let key = (sim.entity_count() as u64..)
            .map(|i| Key::derive(player, self.game.next_tick(), i))
            .find(|&key| !sim.contains(key))
            .expect("pickup key space exhausted");
        let visible = |s: &Simulation, k| s.get::<Pickup>(k).is_some_and(|p| !p.collected());
        self.game.spawn(
            key,
            Pickup::for_actor(player).at(Position::metres(x, y, z)?),
        )?;
        self.attach(
            key,
            (0., 0., 0.),
            Shape::cuboid((0.41, 0.41, 0.41), 0xff8617)
                .rotated(32., 22., 45.)
                .visible_when(visible),
        )?;
        self.attach(
            key,
            (0., 0.055, 0.),
            Shape::cuboid((0.39, 0.39, 0.39), 0xffe344)
                .rotated(32., 22., 45.)
                .visible_when(visible),
        )?;
        Ok(key)
    }
}

#[test]
fn late_events_and_capacity_have_a_permanent_cutoff() {
    let mut cues = Cues {
        latest: 20,
        ..Default::default()
    };
    let event = |tick, entity| EventId {
        tick,
        entity: Key(entity),
        kind: Jumped::KIND,
        occurrence: 0,
    };
    assert!(!cues.first(event(11, 0)));
    assert!(cues.first(event(12, 0)));
    assert!(!cues.first(event(12, 0)));
    for i in 0..20000 {
        assert!(cues.first(event(20, i)));
    }
    assert_eq!(cues.heard.len(), 16384);
    for i in 0..20000 {
        assert!(!cues.first(event(20, i)));
    }
}
