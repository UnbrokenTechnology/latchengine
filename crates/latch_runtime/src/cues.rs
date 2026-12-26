//! A client's heard history belongs to one game session. It survives rollback.
use crate::footsteps::{step_sound, Footfall, Footsteps};
use crate::{Client, Key, Position, Result, Shape};
use latch_audio::{Group, Output, Play, Priority, Tone, Volumes};
use latch_core::{
    events::{Event, EventId, Occurred},
    feedback::{Collected, Jumped, Landed, Pickup, Returned},
    scheduler::Simulation,
    units::UNITS_PER_METRE,
};
use latch_net::transport::TickEvents;
use latch_render::{
    history::{PresentationHistory, Sample},
    scene::Scene,
    text::{Anchor, Label},
};
use std::{
    any::Any,
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    fmt::{self, Write},
};

const LATE_TICKS: u64 = 8;
const HISTORY_LIMIT: usize = 16_384;
const FULL_LANDING_MPS: f32 = 7.;

/// What a cue says. Made from a string, or from `format_args!`: then nothing
/// is allocated for up to 64 bytes.
#[derive(Clone)]
pub struct Text(Words);
#[derive(Clone)]
enum Words {
    Whole(Cow<'static, str>),
    Short(Short),
}
#[derive(Clone)]
struct Short {
    bytes: [u8; 64],
    len: usize,
}
impl Write for Short {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.len + text.len();
        let room = self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?;
        room.copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}
impl Text {
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Words::Whole(text) => text,
            // Whole strings were written.
            Words::Short(text) => std::str::from_utf8(&text.bytes[..text.len]).unwrap_or_default(),
        }
    }
}
impl From<&'static str> for Text {
    fn from(text: &'static str) -> Self {
        Self(Words::Whole(text.into()))
    }
}
impl From<String> for Text {
    fn from(text: String) -> Self {
        Self(Words::Whole(text.into()))
    }
}
impl From<Cow<'static, str>> for Text {
    fn from(text: Cow<'static, str>) -> Self {
        Self(Words::Whole(text))
    }
}
impl From<fmt::Arguments<'_>> for Text {
    fn from(text: fmt::Arguments<'_>) -> Self {
        let mut short = Short {
            bytes: [0; 64],
            len: 0,
        };
        match short.write_fmt(text) {
            Ok(()) => Self(Words::Short(short)),
            Err(_) => text.to_string().into(),
        }
    }
}

#[derive(Clone)]
pub struct Cue {
    pub sound: Option<Tone>,
    pub group: Group,
    pub strength: f32,
    pub text: Option<Text>,
    pub broadcast: bool,
}
impl Default for Cue {
    fn default() -> Self {
        Self {
            sound: None,
            group: Group::Effects,
            strength: 1.,
            text: None,
            broadcast: false,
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
    pub fn tell_everybody(mut self) -> Self {
        self.broadcast = true;
        self
    }
    pub fn message(mut self, text: impl Into<Text>) -> Self {
        self.text = Some(text.into());
        self
    }
}

/// Event IDs in order. New ones come at or near the end.
#[derive(Default)]
struct Ids(VecDeque<EventId>);
impl Ids {
    fn contains(&self, id: &EventId) -> bool {
        self.0.binary_search(id).is_ok()
    }
    fn insert(&mut self, id: EventId) {
        if let Err(place) = self.0.binary_search(&id) {
            self.0.insert(place, id);
        }
    }
    fn remove(&mut self, id: &EventId) {
        if let Ok(place) = self.0.binary_search(id) {
            self.0.remove(place);
        }
    }
    fn from(&self, first: &EventId) -> impl Iterator<Item = &EventId> {
        self.0.range(self.0.partition_point(|id| id < first)..)
    }
}

type Rule = Box<dyn Fn(Key, &dyn Any) -> (Key, Cue)>;
pub struct Cues {
    pub(crate) steps: Footsteps,
    rules: BTreeMap<&'static str, Rule>,
    heard: Ids,
    /// The tick presented last, and the span of ticks last run again
    /// (first tick, tick that was the latest when it began).
    shown: Option<u64>,
    again: Option<(u64, u64)>,
    /// Events of that span that happened again in the new run.
    confirmed: Ids,
    history: PresentationHistory,
    restarting: bool,
    retired: Option<EventId>,
    output: Option<Box<dyn Output>>,
    pub volumes: Volumes,
}
impl Default for Cues {
    fn default() -> Self {
        let mut cues = Self {
            steps: Default::default(),
            rules: BTreeMap::new(),
            heard: Ids::default(),
            shown: None,
            again: None,
            confirmed: Ids::default(),
            history: Default::default(),
            restarting: false,
            retired: None,
            output: None,
            volumes: Volumes::default(),
        };
        cues.on::<Collected>(|pickup| Cue::pickup().message(format_args!("+{}", pickup.points)));
        cues.on::<Footfall>(step_sound);
        cues.on::<Jumped>(|_| Cue::sound(Tone::JUMP));
        cues.on::<Returned>(|_| Cue::sound(Tone::RETURN).message("Back at start"));
        cues.on::<Landed>(|landing| {
            let mut cue = Cue::sound(Tone::LAND);
            // A normal full-height jump is close to 7 m/s at contact.
            cue.strength = (landing.metres_per_second() / FULL_LANDING_MPS).clamp(0., 1.);
            cue
        });
        cues
    }
}
impl Cues {
    pub fn on<E: Event>(&mut self, response: impl Fn(&E) -> Cue + 'static) {
        self.rules.insert(
            E::KIND,
            Box::new(move |entity, payload| {
                let event = payload
                    .downcast_ref::<E>()
                    .expect("two event types share a kind");
                (event.subject(entity), response(event))
            }),
        );
    }
    pub fn enabled<E: Event>(&self) -> bool {
        self.rules.contains_key(E::KIND)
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
        if self.history.latest_tick().saturating_sub(id.tick) > LATE_TICKS
            || self.retired.is_some_and(|old| id <= old)
        {
            return false;
        }
        if self.heard.contains(&id) {
            self.confirmed.insert(id);
            return false;
        }
        if let Some(moved) = self.moved(id) {
            // Heard already, for a tick the correction took it away from.
            self.heard.remove(&moved);
            self.heard.insert(id);
            self.confirmed.insert(id);
            return false;
        }
        // Neither this function nor `moved` looks further back than this.
        let oldest = self.history.latest_tick().saturating_sub(2 * LATE_TICKS);
        while self.heard.0.front().is_some_and(|old| old.tick < oldest) {
            self.heard.0.pop_front();
        }
        self.heard.insert(id);
        if self.heard.0.len() > HISTORY_LIMIT {
            self.retired = self.heard.0.pop_front();
        }
        true
    }

    /// After ticks were run again with a late intent, an event can come
    /// out a few ticks earlier or later than in the run that was heard (a
    /// pickup reached two ticks later). It is the same event to the ear:
    /// find the heard one that the new run has not confirmed, of the same
    /// entity, kind and number, at most `LATE_TICKS` away.
    fn moved(&self, id: EventId) -> Option<EventId> {
        let (from, to) = self.again?;
        let first = EventId {
            tick: id.tick.saturating_sub(LATE_TICKS).max(from),
            entity: Key(0),
            kind: "",
            occurrence: 0,
        };
        self.heard
            .from(&first)
            .take_while(|old| old.tick <= to && old.tick <= id.tick + LATE_TICKS)
            .find(|old| {
                (old.entity, old.kind, old.occurrence) == (id.entity, id.kind, id.occurrence)
                    && !self.confirmed.contains(old)
            })
            .copied()
    }

    /// Start a new playthrough explicitly, including a restart near tick zero.
    pub fn restart(&mut self) {
        self.history = Default::default();
        self.restarting = true;
    }
    pub(crate) fn observe(&mut self, state: &Simulation, scene: &mut Scene) {
        if self.restarting {
            scene.restart_footfalls();
            self.restarting = false;
        }
        if self.history.observe(state) == Sample::Fresh {
            self.steps = Default::default();
            self.retired = None;
            self.heard.0.clear();
            self.shown = None;
            self.again = None;
            self.confirmed.0.clear();
        }
    }

    /// Present after each completed tick, including catch-up.
    pub fn present(&mut self, state: &Simulation, scene: &mut Scene) {
        self.observe(state, scene);
        let tick = state.tick_number().saturating_sub(1);
        if let Some(last) = self.shown.filter(|&last| tick <= last) {
            self.again = Some((tick, last));
            self.confirmed.0.clear();
        }
        self.shown = Some(tick);
        self.hear(state, scene, state.events());
        self.footsteps(state, scene);
    }

    /// The server ran these ticks again after a late input. Call after
    /// `observe` and before `present` of the state they led to, which is
    /// also where their sounds come from.
    pub(crate) fn corrected(&mut self, state: &Simulation, scene: &mut Scene, ticks: &TickEvents) {
        let (Some(first), Some(last)) = (ticks.first_tick(), self.shown) else {
            return;
        };
        self.again = Some((first, last));
        self.confirmed.0.clear();
        for (_, events) in ticks.iter() {
            self.hear(state, scene, events);
        }
    }

    /// A tick whose state came too late to be shown.
    pub(crate) fn missed(
        &mut self,
        state: &Simulation,
        scene: &mut Scene,
        tick: u64,
        events: &[Occurred],
    ) {
        self.shown = self.shown.max(Some(tick));
        self.hear(state, scene, events);
    }

    fn hear(&mut self, state: &Simulation, scene: &mut Scene, events: &[Occurred]) {
        for event in events {
            self.respond(state, scene, event.id, event.payload(), Priority::Normal);
        }
    }

    /// Report a view-only fact for the last completed tick. Number repeated
    /// contacts of this kind on this actor from zero in stable order.
    pub fn local<E: Event>(
        &mut self,
        state: &Simulation,
        scene: &mut Scene,
        actor: Key,
        occurrence: u32,
        event: E,
    ) {
        self.observe(state, scene);
        let id = EventId {
            tick: state.tick_number().saturating_sub(1),
            entity: actor,
            kind: E::KIND,
            occurrence,
        };
        self.respond(state, scene, id, &event, Priority::Detail);
    }

    fn respond(
        &mut self,
        state: &Simulation,
        scene: &mut Scene,
        id: EventId,
        payload: &dyn Any,
        priority: Priority,
    ) {
        if !self.rules.contains_key(id.kind) || !self.first(id) {
            return;
        }
        let (subject, cue) = self.rules[id.kind](id.entity, payload);
        if cue.broadcast || scene.followed() == Some(subject) {
            if let Some(text) = cue.text {
                scene.hud.message(text.as_str(), state.tick_number());
            }
        }
        if let (Some(output), Some(tone)) = (&mut self.output, cue.sound) {
            let listener = scene
                .followed()
                .and_then(|key| state.get::<Position>(key))
                .unwrap_or_default();
            let source = state.get::<Position>(subject).unwrap_or(listener);
            let (sin, cos) = scene.camera.heading().to_radians().sin_cos();
            let delta = [
                (source.x, listener.x),
                (source.y, listener.y),
                (source.z, listener.z),
            ]
            .map(|(source, listener)| {
                (i64::from(source) - i64::from(listener)) as f32 / UNITS_PER_METRE as f32
            });
            let mut play = Play::spatial(
                tone,
                cue.group,
                self.volumes,
                cue.strength,
                delta,
                [cos, 0., -sin],
            );
            play.priority = priority;
            output.play(play);
        }
    }
}

pub(crate) fn pickup_shapes(scene: &mut Scene) {
    for (height, size, colour) in [(0., 0.41, 0xff8617), (0.055, 0.39, 0xffe344)] {
        scene
            .repeat_static::<Pickup>(
                Position::metres(0., height, 0.).unwrap(),
                Shape::cuboid((size, size, size), colour).rotated(32., 22., 45.),
            )
            .expect("valid pickup shape");
    }
}

impl Client {
    pub fn show_score(&mut self, player: Key) {
        self.show_score_named(player, &format!("Player {}", player.0));
    }
    pub fn show_score_named(&mut self, player: Key, name: &str) {
        self.scene.hud.labels.push(Label::bound(
            Anchor::TopLeft,
            format!("{name}  "),
            move |state| state.score(player),
        ));
    }
    pub fn pickup(&mut self, point: (f64, f64, f64)) -> Result<Key> {
        self.pickup_worth(point, 1)
    }
    pub fn pickup_worth(&mut self, (x, y, z): (f64, f64, f64), points: u32) -> Result<Key> {
        let simulation = self.game.simulation();
        let key = (simulation.entity_count() as u64..)
            .map(|index| Key::derive(Key(0), self.game.next_tick(), index))
            .find(|&key| !simulation.contains(key))
            .expect("pickup key space exhausted");
        self.game
            .spawn(key, Pickup { points }.at(Position::metres(x, y, z)?))?;
        Ok(key)
    }
}

#[test]
fn late_events_and_capacity_have_a_permanent_cutoff() {
    let mut cues = Cues::default();
    let mut game = crate::Game::new();
    for _ in 0..21 {
        game.step().unwrap();
    }
    cues.history.observe(game.simulation());
    let event = |tick, entity| EventId {
        tick,
        entity: Key(entity),
        kind: Jumped::KIND,
        occurrence: 0,
    };
    assert!(!cues.first(event(11, 0)));
    assert!(cues.first(event(12, 0)));
    assert!(!cues.first(event(12, 0)));
    for entity in 0..20000 {
        assert!(cues.first(event(20, entity)));
    }
    assert_eq!(cues.heard.0.len(), 16384);
    for entity in 0..20000 {
        assert!(!cues.first(event(20, entity)));
    }
}

#[test]
fn a_text_of_any_length_is_whole() {
    for length in [0, 5, 63, 64, 65, 300] {
        let text = "é".repeat(length / 2) + if length % 2 == 1 { "x" } else { "" };
        assert_eq!(Text::from(format_args!("{text}")).as_str(), text);
        assert_eq!(Text::from(text.clone()).as_str(), text);
    }
}

#[test]
fn only_events_that_can_come_again_are_remembered() {
    let mut cues = Cues::default();
    let mut game = crate::Game::new();
    for tick in 0..200 {
        game.step().unwrap();
        cues.history.observe(game.simulation());
        let id = |tick| EventId {
            tick,
            entity: Key(1),
            kind: Jumped::KIND,
            occurrence: 0,
        };
        assert!(cues.first(id(tick)));
        assert!(!cues.first(id(tick.saturating_sub(LATE_TICKS))));
        assert!(cues.heard.0.len() <= 2 * LATE_TICKS as usize + 1);
    }
}
