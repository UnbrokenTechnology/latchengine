//! Playing through the server: keys go in at the client, the server runs
//! the game, and the client's picture and sound follow what it sends.
use latch_net::in_process::{self, ServerSide};
use latch_net::transport::{Disconnected, InputPacket, ServerEnd, StatePacket};
use latch_runtime::*;
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const HERO: Key = Key(2);
const TICKS: u64 = 110;

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<Play>>>);
impl Output for Log {
    fn play(&mut self, sound: Play) -> bool {
        self.0.borrow_mut().push(sound);
        true
    }
}
impl Log {
    fn counts(&self) -> [usize; 3] {
        [Tone::PICKUP, Tone::JUMP, Tone::LAND]
            .map(|tone| self.0.borrow().iter().filter(|p| p.tone == tone).count())
    }
}

/// A walker with a pickup in its path, and a key that makes a bot run.
fn client() -> Result<(Client, Log, Key)> {
    let mut room = Room::new(16., 8., 8.)?;
    room.platform((0., -0.25, 0.), (16., 0.5, 8.), 0x69db84)?;
    assert_eq!(room.walking_player(0xffad26)?, HERO);
    let settings = CharacterSettings::default();
    let start = Position::metres(-3., settings.height / 2., -2.)?;
    let mut client = room.client;
    let bot = Key(50);
    client.game.spawn(bot, settings.at(start)?)?;
    let run = client
        .devices
        .bind(KeyCode::KeyR, Locomotion::walking(127, 0));
    client.sources.possess(bot, run);
    client.pickup((1.5, 0.9, 0.))?;
    let log = Log::default();
    client.cues.output(log.clone());
    Ok((client, log, bot))
}

fn keyboard(devices: &mut Devices, tick: u64) {
    use KeyCode::*;
    match tick {
        5 => devices.key(KeyD, true),
        12 => devices.key(Space, true),
        14 => devices.key(Space, false),
        20 => devices.key(KeyR, true),
        45 => devices.key(KeyD, false),
        50 => devices.key(KeyR, false),
        52 => devices.key(Space, true),
        53 => devices.key(Space, false),
        _ => {}
    }
}

/// A connection with a delay of up to 16 ticks on the way to the server,
/// another one for every packet.
struct Delayed {
    inner: ServerSide,
    late: Box<dyn FnMut() -> u64 + Send>,
    held: VecDeque<(u64, InputPacket)>,
    now: u64,
}
impl ServerEnd for Delayed {
    fn receive(&mut self) -> Result<Option<InputPacket>, Disconnected> {
        while let Ok(Some(packet)) = self.inner.receive() {
            let at = packet.tick + (self.late)();
            self.held.push_back((at, packet));
        }
        let due = self.held.iter().position(|(at, _)| *at <= self.now);
        Ok(due.and_then(|i| self.held.remove(i)).map(|(_, p)| p))
    }
    fn send(&mut self, packet: StatePacket) -> Result<(), Disconnected> {
        self.now = packet.state.tick();
        self.inner.send(packet)
    }
}

struct Played {
    hash: u64,
    sounds: [usize; 3],
    authority: Authority,
}

/// One client update and one server tick in turn, without a clock.
fn play(late: impl FnMut() -> u64 + Send + 'static) -> Result<Played> {
    let (client, log, bot) = client()?;
    let (inner, client_end) = in_process::pair();
    let delayed = Delayed {
        inner,
        late: Box::new(late),
        held: VecDeque::new(),
        now: 0,
    };
    let (mut authority, mut player) = client.split(delayed, client_end);
    authority.publish();
    let start = Instant::now();
    for tick in 0..TICKS {
        keyboard(&mut player.devices, tick);
        let mut shown = 0;
        player.update(start + Duration::from_millis(16 * tick), |state| {
            shown += 1;
            assert_eq!(state.tick_number(), tick);
        })?;
        assert_eq!(shown, 1);
        // The picture is of the server's state, not of a guess.
        let server = authority.game.simulation();
        assert_eq!(player.state().state_hash(), server.state_hash());
        authority.step()?;
    }
    player.update(start + Duration::from_millis(16 * TICKS), |_| {})?;
    let moved = authority.game.get::<Position>(bot).unwrap().x;
    assert!(moved > Position::metres(-1.5, 0., 0.)?.x, "R was held");
    assert_eq!(authority.refused(), 0);
    assert_eq!(player.state().score(HERO), 1);
    Ok(Played {
        hash: player.state().state_hash(),
        sounds: log.counts(),
        authority,
    })
}

#[test]
fn a_slow_connection_ends_in_the_same_game_with_every_sound_once() -> Result<()> {
    let on_time = play(|| 0)?;
    assert_eq!(on_time.authority.game.rollbacks().count, 0);
    assert_eq!(on_time.sounds[0], 1);
    assert_eq!(on_time.sounds[1], 2);
    // A sound more than 8 ticks late is left out, so only up to there every
    // sound is heard; the state is the same up to 16.
    for (seed, latest) in [(3, 8), (11, 8), (2026, 8), (3, 16), (11, 16), (2026, 16)] {
        let mut state: u64 = seed;
        let late = play(move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) % (latest + 1)
        })?;
        assert!(late.authority.game.rollbacks().count > 5);
        assert_eq!(late.hash, on_time.hash, "seed {seed}");
        for (heard, all) in late.sounds.iter().zip(on_time.sounds).take(2) {
            assert!(*heard <= all, "seed {seed}: twice");
            assert!(latest > 8 || *heard == all, "seed {seed}: missing");
        }
    }
    Ok(())
}

/// The same game as the local loop, which steps under the window.
#[test]
fn the_server_plays_the_game_of_the_local_loop() -> Result<()> {
    let (mut local, ..) = client()?;
    for tick in 0..TICKS {
        keyboard(&mut local.devices, tick);
        local.advance(Duration::from_millis(16), |_, _| {})?;
    }
    assert_eq!(play(|| 0)?.hash, local.game.simulation().state_hash());
    Ok(())
}

/// A window that draws at 8 Hz: the server keeps its rate, the held key
/// arrives (late, through the rollback), and what is shown is the server's.
#[test]
fn a_slow_window_is_only_slow_for_itself() -> Result<()> {
    let (client, ..) = client()?;
    let (server_end, client_end) = in_process::pair();
    let (mut authority, mut player) = client.split(server_end, client_end);
    let log = Arc::new(Mutex::new(std::collections::BTreeMap::new()));
    let writer = log.clone();
    authority.observe(move |tick, state| {
        let hash = state.state_hash();
        writer.lock().unwrap().entry(tick).or_insert(hash);
    });
    player.devices.key(KeyCode::KeyD, true);
    let server = Server::start(authority)?;
    let start = Instant::now();
    let mut shown = Vec::new();
    while start.elapsed() < Duration::from_millis(1500) {
        player.update(Instant::now(), |state| {
            shown.push((state.tick_number(), state.state_hash()));
        })?;
        std::thread::sleep(Duration::from_millis(125));
    }
    let due = start.elapsed().as_millis() as u64 / 16;
    let ran = server.next_tick();
    let end = server.stop()?;
    println!("{ran} of {due} ticks, {:?}", end.authority.game.rollbacks());
    assert!(ran * 10 >= due * 9, "{ran} of {due} ticks");
    assert!(end.authority.game.rollbacks().count > 0);
    let begin = Position::default().x;
    assert!(end.authority.game.get::<Position>(HERO).unwrap().x > begin);
    let log = log.lock().unwrap();
    assert!(shown.len() > 20);
    for (tick, hash) in shown.into_iter().filter(|(tick, _)| *tick > 0) {
        assert_eq!(hash, log[&(tick - 1)], "state before tick {tick}");
    }
    Ok(())
}
