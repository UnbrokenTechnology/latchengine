//! The authoritative server: late inputs give the states of inputs on time,
//! the client is shown exactly the server's states, and nothing a client
//! does or leaves undone reaches the server's clock.

use latch_core::character::CharacterSettings;
use latch_core::feedback::{Pickup, Score};
use latch_core::scheduler::{Simulation, StateFrame, View, ROLLBACK_TICKS};
use latch_core::time::TICK_MS;
use latch_core::{Game, Key, LevelBox, Position};
use latch_net::in_process::{self, STATES_WAITING};
use latch_net::transport::{
    ClientEnd, Disconnected, InputPacket, SeatGoal, ServerEnd, StatePacket,
};
use latch_services::authority::{Authority, INPUT_AHEAD_TICKS};
use latch_services::character::{Jump, Locomotion};
use latch_services::intents::{ai, Sources, WireIntent};
use latch_services::seat::Seat;
use latch_services::server::Server;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HERO: Key = Key(1);
const BOT: Key = Key(2);
const TICKS: u64 = 120;

/// Someone who walks and jumps, a bot that follows, and pickups that are
/// despawned when reached.
fn authority(link: impl ServerEnd + 'static) -> Authority {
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

fn lcg(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |bound| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % bound
    }
}

/// A seeded player: a direction for a while, sometimes a jump.
fn script(seed: u64) -> Vec<Locomotion> {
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

fn packet(tick: u64, goal: Locomotion) -> InputPacket {
    InputPacket {
        tick,
        shown: 0,
        goals: vec![SeatGoal {
            seat: 0,
            goal: goal.encode().to_vec(),
        }],
    }
}

/// Another transport: it delivers each packet before a chosen tick and
/// keeps every state. The authority cannot tell the difference.
#[derive(Default)]
struct Scripted {
    arrivals: BTreeMap<u64, Vec<InputPacket>>,
    now: u64,
    states: Arc<Mutex<Vec<StateFrame>>>,
}
impl ServerEnd for Scripted {
    fn receive(&mut self) -> Result<Option<InputPacket>, Disconnected> {
        Ok(self.arrivals.get_mut(&self.now).and_then(Vec::pop))
    }
    fn send(&mut self, packet: StatePacket) -> Result<(), Disconnected> {
        self.now = packet.state.tick();
        self.states.lock().unwrap().push(packet.state);
        Ok(())
    }
}

struct Run {
    /// The settled hash of every tick.
    hashes: Vec<u64>,
    /// The hash of every tick when it ran first, as published.
    published: Vec<u64>,
    states: Vec<StateFrame>,
    authority: Authority,
}

/// Run the script with the input of tick `t` arriving `late(t)` ticks after
/// it, or never.
fn run(script: &[Locomotion], mut late: impl FnMut(u64) -> Option<u64>) -> Run {
    let mut link = Scripted::default();
    for (tick, &goal) in script.iter().enumerate() {
        let tick = tick as u64;
        if let Some(late) = late(tick) {
            let arrivals = link.arrivals.entry(tick + late).or_default();
            arrivals.push(packet(tick, goal));
        }
    }
    let states = link.states.clone();
    let mut authority = authority(link);
    let log = Arc::new(Mutex::new(Vec::new()));
    let writer = log.clone();
    authority.observe(move |tick, state| {
        writer.lock().unwrap().push((tick, state.state_hash()));
    });
    // Time for the last late inputs to come.
    for _ in 0..TICKS + ROLLBACK_TICKS + 1 {
        authority.step().unwrap();
    }
    let (mut settled, mut first) = (BTreeMap::new(), BTreeMap::new());
    for &(tick, hash) in log.lock().unwrap().iter() {
        settled.insert(tick, hash);
        first.entry(tick).or_insert(hash);
    }
    let states = std::mem::take(&mut *states.lock().unwrap());
    Run {
        hashes: settled.into_values().collect(),
        published: first.into_values().collect(),
        states,
        authority,
    }
}

#[test]
fn late_inputs_give_the_states_of_inputs_on_time() {
    for seed in [1, 5, 99, 2026, 77, 4242] {
        let script = script(seed);
        let on_time = run(&script, |_| Some(0));
        assert_eq!(on_time.authority.game.rollbacks().count, 0);
        assert_eq!(on_time.published, on_time.hashes);
        let silent = run(&script, |_| None);
        assert_ne!(silent.hashes, on_time.hashes, "the inputs matter");

        let mut next = lcg(seed ^ 0xABCD);
        let late = run(&script, |_| Some(next(ROLLBACK_TICKS + 1)));
        let rollbacks = late.authority.game.rollbacks();
        assert!(rollbacks.count > 20, "seed {seed}: {rollbacks:?}");
        assert_eq!(late.authority.refused(), 0);
        assert_eq!(late.hashes, on_time.hashes, "seed {seed}");
        assert_ne!(late.published, on_time.published, "they were late");
        let hero = |run: &Run| run.authority.game.get::<Position>(HERO);
        assert_eq!(hero(&late), hero(&on_time));

        // Whatever was sent is what the client shows, corrected or not.
        for run in [&on_time, &late] {
            let mut view = View::new();
            for (state, hash) in run.states.iter().zip(&run.published) {
                view.show(state).unwrap();
                assert_eq!(view.state().state_hash(), *hash, "tick {}", state.tick());
            }
        }
    }
}

#[test]
fn inputs_outside_the_window_are_refused_and_change_nothing() {
    let walk = Locomotion::walking(127, 0);
    let mut script = vec![Locomotion::default(); TICKS as usize];
    script[40] = walk;
    let idle = run(&script, |_| None);
    // 16 ticks late is the last that counts.
    let edge = run(&script, |t| (t == 40).then_some(ROLLBACK_TICKS));
    assert_ne!(edge.hashes, idle.hashes);
    assert_eq!(edge.authority.refused(), 0);
    let over = run(&script, |t| (t == 40).then_some(ROLLBACK_TICKS + 1));
    assert_eq!(over.hashes, idle.hashes);
    assert_eq!(over.authority.refused(), 1);
    assert_eq!(over.authority.game.rollbacks().count, 0);

    // Too far ahead, no such seat, not a goal.
    let mut link = Scripted::default();
    let mut lost = packet(3, walk);
    lost.goals[0].seat = 7;
    let mut broken = packet(3, walk);
    broken.goals[0].goal.push(0);
    let far = packet(INPUT_AHEAD_TICKS + 1, walk);
    link.arrivals.insert(0, vec![far, lost, broken]);
    let mut authority = authority(link);
    for _ in 0..TICKS {
        authority.step().unwrap();
    }
    assert_eq!(authority.refused(), 3);
    assert_eq!(
        authority.game.simulation().state_hash(),
        idle.hashes[TICKS as usize - 1]
    );
}

/// The first hash of every tick, written on the server's thread.
type Log = Arc<Mutex<BTreeMap<u64, u64>>>;
fn log(authority: &mut Authority) -> Log {
    let log = Log::default();
    let writer = log.clone();
    authority.observe(move |tick, state: &Simulation| {
        let hash = state.state_hash();
        writer.lock().unwrap().entry(tick).or_insert(hash);
    });
    log
}

#[test]
fn the_client_shows_the_servers_state_at_every_acknowledged_tick() {
    let (server_end, mut client) = in_process::pair_holding(1000);
    let mut authority = authority(server_end);
    let log = log(&mut authority);
    let (wake, woken) = std::sync::mpsc::channel();
    client.wake_with(Box::new(move || {
        let _ = wake.send(());
    }));
    let server = Server::start_for(authority, TICKS).unwrap();
    let script = script(8);
    let mut view = View::new();
    let mut acknowledged = Vec::new();
    'connected: loop {
        // No polling: the transport says when there is something.
        woken.recv_timeout(Duration::from_secs(20)).unwrap();
        loop {
            match client.receive() {
                Ok(Some(packet)) => view.show(&packet.state).unwrap(),
                Ok(None) => break,
                Err(Disconnected) => break 'connected,
            }
            let tick = view.tick().unwrap();
            acknowledged.push((tick, view.state().state_hash()));
            if let Some(&goal) = script.get(tick as usize) {
                let mut input = packet(tick, goal);
                input.shown = tick;
                let _ = client.send(input);
            }
        }
    }
    let end = server.stop().unwrap();
    let log = log.lock().unwrap();
    assert_eq!(acknowledged.len() as u64, TICKS + 1);
    for &(tick, hash) in &acknowledged[1..] {
        assert_eq!(hash, log[&(tick - 1)], "state before tick {tick}");
    }
    // It really was a conversation.
    assert!(end.authority.acknowledged() > Some(TICKS / 2));
    assert_ne!(
        end.authority.game.get::<Position>(HERO),
        run(&script, |_| None).authority.game.get::<Position>(HERO)
    );
}

/// Ticks run in `time`, the ticks that were due, and the longest wait of
/// the client's end between two looks.
fn rate(time: Duration, mut client_frame: impl FnMut(&mut in_process::ClientSide)) -> (u64, u64) {
    let (server_end, mut client) = in_process::pair();
    let server = Server::start(authority(server_end)).unwrap();
    let start = Instant::now();
    while start.elapsed() < time {
        client_frame(&mut client);
    }
    let due = start.elapsed().as_millis() as u64 / TICK_MS;
    let ran = server.next_tick();
    server.stop().unwrap();
    (ran, due)
}

#[test]
fn a_stalled_or_slow_client_does_not_slow_the_server() {
    let time = Duration::from_millis(1600);
    // Side by side, so that a busy machine is busy for all of them.
    let (quick, stalled, slow) = std::thread::scope(|scope| {
        let quick = scope.spawn(|| {
            rate(time, |client| {
                while let Ok(Some(_)) = client.receive() {}
                std::thread::sleep(Duration::from_millis(4));
            })
        });
        // Never looks.
        let stalled = scope.spawn(|| rate(time, |_| std::thread::sleep(time)));
        // Takes one state per 200 ms "frame" and answers late.
        let slow = scope.spawn(|| {
            rate(time, |client| {
                if let Ok(Some(state)) = client.receive() {
                    let tick = state.state.tick();
                    let _ = client.send(packet(tick, Locomotion::walking(127, 0)));
                }
                std::thread::sleep(Duration::from_millis(200));
            })
        });
        (
            quick.join().unwrap(),
            stalled.join().unwrap(),
            slow.join().unwrap(),
        )
    });
    println!("ticks run / due: quick {quick:?}, stalled {stalled:?}, slow {slow:?}");
    for (ran, due) in [quick, stalled, slow] {
        assert!(ran <= due + 1, "never ahead of its clock: {ran} of {due}");
        assert!(ran * 10 >= due * 9, "{ran} of {due} ticks");
    }
}

#[test]
fn states_nobody_takes_do_not_pile_up() {
    let (server_end, mut client) = in_process::pair();
    let mut authority = authority(server_end);
    for _ in 0..100 {
        authority.step().unwrap();
    }
    let mut ticks = Vec::new();
    while let Ok(Some(packet)) = client.receive() {
        ticks.push(packet.state.tick());
    }
    assert_eq!(ticks.len(), STATES_WAITING);
    assert_eq!(ticks.last(), Some(&100), "the present is what is kept");
}

#[test]
fn stopping_ends_the_thread_and_the_connection() {
    for by_drop in [false, true] {
        let (server_end, mut client) = in_process::pair();
        let mut authority = authority(server_end);
        // Lives in the authority, so only as long as its thread or a
        // returned game does.
        let alive = Arc::new(());
        let gone = Arc::downgrade(&alive);
        authority.observe(move |_, _| {
            let _ = &alive;
        });
        let server = Server::start(authority).unwrap();
        while server.next_tick() < 3 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let asked = Instant::now();
        if by_drop {
            drop(server);
        } else {
            let end = server.stop().unwrap();
            assert!(end.authority.game.next_tick() >= 3);
            assert!(gone.upgrade().is_some(), "the game came back");
        }
        assert!(gone.upgrade().is_none(), "the thread left nothing behind");
        assert!(asked.elapsed() < Duration::from_secs(2));
        while let Ok(Some(_)) = client.receive() {}
        assert!(client.receive().is_err());
    }
    // A client that goes away does not stop the server.
    let (server_end, client) = in_process::pair();
    drop(client);
    let server = Server::start_for(authority(server_end), 10).unwrap();
    while !server.is_finished() {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(server.stop().unwrap().authority.game.next_tick(), 10);
}

#[test]
fn an_error_or_a_panic_on_the_server_is_returned() {
    let (server_end, _client) = in_process::pair();
    let mut authority = authority(server_end);
    authority.observe(|tick, _| assert!(tick < 4, "a bug in tick {tick}"));
    let server = Server::start(authority).unwrap();
    while !server.is_finished() {
        std::thread::sleep(Duration::from_millis(2));
    }
    let error = server.stop().err().expect("it panicked").to_string();
    assert!(error.contains("a bug in tick 4"), "{error}");
}
