//! A small game on a server, and a seeded player for it.

use latch_core::character::{CharacterSettings, Jump, Locomotion};
use latch_core::feedback::{Pickup, Score};
use latch_core::{Game, Key, LevelBox, Position};
use latch_net::intents::{ai, Sources, WireIntent};
use latch_net::seat::Seat;
use latch_net::server::Authority;
use latch_net::transport::{InputPacket, SeatGoals, ServerEnd};

pub const HERO: Key = Key(1);
pub const BOT: Key = Key(2);
pub const TICKS: u64 = 120;

/// Someone who walks and jumps, a bot that follows, and pickups that are
/// despawned when reached.
pub fn authority(link: impl ServerEnd + 'static) -> Authority {
    let mut game = Game::new();
    let floor = LevelBox::metres([0., -0.25, 0.], [40., 0.5, 40.]).unwrap();
    game.spawn_box(Key(100), floor).unwrap();
    let settings = CharacterSettings::default();
    for (key, x) in [(HERO, 0.), (BOT, -3.)] {
        let centre = Position::metres(x, settings.height / 2., 0.).unwrap();
        let body = settings.at(centre).unwrap().with(Score::default());
        game.spawn(key, body).unwrap();
    }
    for i in 0..6u32 {
        let at = Position::metres(1.5 * f64::from(i) - 3., 0.9, 0.8).unwrap();
        game.spawn(Key(200 + u64::from(i)), Pickup { points: 1 }.at(at))
            .unwrap();
    }
    let seat = Seat::<Locomotion>::default();
    let mut sources = Sources::default();
    sources.possess(HERO, seat.clone());
    sources.possess(
        BOT,
        ai(|me, state| {
            let place = |key| state.get::<Position>(key).unwrap_or_default();
            let toward = |a: i32, b: i32| (b - a).signum() as i8 * 100;
            let (mine, theirs) = (place(me), place(HERO));
            Locomotion::walking(toward(mine.x, theirs.x), toward(mine.z, theirs.z))
        }),
    );
    let inlet = seat.serve(<Locomotion as WireIntent>::decode);
    Authority::new(game, sources, vec![inlet], link)
}

pub fn lcg(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |bound| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % bound
    }
}

/// A seeded player: a direction for a while, sometimes a jump.
pub fn script(seed: u64) -> Vec<Locomotion> {
    let mut next = lcg(seed);
    let mut goal = Locomotion::default();
    (0..TICKS)
        .map(|_| {
            if next(8) == 0 {
                let axis = |v: u64| (v as i32 * 127 - 127) as i8;
                goal = Locomotion::walking(axis(next(3)), axis(next(3)));
            }
            goal.jump = match next(12) {
                0 => Jump::TAKE_OFF_AND_SUSTAIN,
                1..=5 => Jump::SUSTAIN,
                _ => Jump::NONE,
            };
            goal
        })
        .collect()
}

pub fn packet(tick: u64, goal: Locomotion) -> InputPacket {
    packet_of(tick, 0, &goal.encode())
}

pub fn packet_of(tick: u64, seat: u32, goal: &[u8]) -> InputPacket {
    let mut goals = SeatGoals::default();
    goals.push(seat, goal);
    InputPacket {
        tick,
        shown: 0,
        goals: goals.into(),
    }
}
