//! Rollback in the default game loop, with no game code for it: a client
//! whose remote player's packets come up to 16 ticks late ends, tick by
//! tick, in the state of a client that got them on time. The keyboard
//! player's samples are kept, the AI is asked again, possessions set
//! between ticks are set again, and no sound plays twice.
use latch_runtime::*;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<Play>>>);
impl Output for Log {
    fn play(&mut self, sound: Play) -> bool {
        self.0.borrow_mut().push(sound);
        true
    }
}
impl Log {
    /// How often each event sound played (footsteps are a view detail).
    fn counts(&self) -> [usize; 3] {
        [Tone::PICKUP, Tone::JUMP, Tone::LAND]
            .map(|tone| self.0.borrow().iter().filter(|p| p.tone == tone).count())
    }
}

const TICKS: u64 = 100;

struct Cast {
    client: Client,
    hero: Key,
    peer: Key,
    bot: Key,
    remote: Remote<Locomotion>,
    log: Log,
}

/// A keyboard player, a remote player with a pickup in its path, and a bot
/// that walks towards wherever the remote player is.
fn cast() -> Result<Cast> {
    let mut room = Room::new(16., 8., 8.)?;
    room.platform((0., -0.25, 0.), (16., 0.5, 8.), 0x69db84)?;
    let hero = room.walking_player(0xffad26)?;
    let settings = CharacterSettings::default();
    let half = settings.height / 2.;
    let peer = room.controlled_player_at(Position::metres(2., half, 2.)?, settings)?;
    let bot = room.controlled_player_at(Position::metres(-3., half, -2.)?, settings)?;
    let mut client = room.client;
    client.pickup((3.3, 0.9, 2.))?;
    let remote = Remote::<Locomotion>::default();
    client.sources.possess(peer, remote.clone());
    client.sources.possess(bot, chase(peer, 127));
    let log = Log::default();
    client.cues.output(log.clone());
    Ok(Cast {
        client,
        hero,
        peer,
        bot,
        remote,
        log,
    })
}

fn chase(target: Key, speed: i8) -> impl Source<Locomotion> {
    ai(move |me, state| {
        let (Some(mine), Some(theirs)) = (state.get::<Position>(me), state.get::<Position>(target))
        else {
            return Locomotion::default();
        };
        let toward = |a: i32, b: i32| (b - a).signum() as i8 * speed;
        Locomotion::walking(toward(mine.x, theirs.x), toward(mine.z, theirs.z))
    })
}

/// What the remote player wants at `tick`: walk to the pickup and beyond,
/// jump twice, turn round.
fn wish(tick: u64) -> Locomotion {
    let mut goal = match tick {
        4..=44 => Locomotion::walking(127, 0),
        45..=70 => Locomotion::walking(-127, 60),
        _ => Locomotion::default(),
    };
    goal.jump = match tick {
        12 | 52 => Jump::TAKE_OFF_AND_SUSTAIN,
        13..=18 | 53..=56 => Jump::SUSTAIN,
        _ => Jump::NONE,
    };
    goal
}

/// The keyboard of the local player, before the frame of `tick`.
fn keyboard(devices: &mut Devices, tick: u64) {
    use KeyCode::*;
    match tick {
        2 => devices.key(KeyA, true),
        9 => devices.key(Space, true),
        11 => devices.key(Space, false),
        17 => {
            devices.key(KeyA, false);
            devices.key(KeyW, true);
        }
        23 => devices.key(Space, true),
        24 => devices.key(Space, false),
        31 => devices.key(KeyD, true),
        38 => devices.key(KeyW, false),
        47 => devices.key(Space, true),
        49 => devices.key(Space, false),
        58 => devices.key(KeyD, false),
        63 => devices.key(KeyS, true),
        77 => devices.key(KeyS, false),
        _ => {}
    }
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

struct Played {
    hashes: Vec<u64>,
    settled: Vec<u64>,
    sounds: [usize; 3],
    score: u64,
    rollbacks: latch_core::game::Rollbacks,
}

/// Play `TICKS` frames of one tick. The packet of tick `t` arrives before
/// the frame of tick `t + lateness(t)`; `None` loses it.
fn play(mut lateness: impl FnMut(u64) -> Option<u64>) -> Result<Played> {
    let mut cast = cast()?;
    let mut arrivals: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for tick in 0..TICKS - 18 {
        if let Some(late) = lateness(tick) {
            arrivals.entry(tick + late).or_default().push(tick);
        }
    }
    let mut hashes: BTreeMap<u64, u64> = BTreeMap::new();
    let mut settled = Vec::new();
    for now in 0..TICKS {
        let c = &mut cast.client;
        assert_eq!(c.game.next_tick(), now);
        keyboard(&mut c.devices, now);
        // Possessions set between ticks, inside spans that are run again.
        match now {
            26 => c.sources.possess(cast.bot, chase(cast.hero, 100)),
            33 => c.sources.release::<Locomotion>(cast.bot),
            36 => c.sources.possess_at(41, cast.bot, chase(cast.peer, 127)),
            _ => {}
        }
        for tick in arrivals.remove(&now).unwrap_or_default() {
            cast.remote.receive(tick, &wish(tick).encode())?;
        }
        c.advance(Duration::from_millis(16), |tick, state| {
            hashes.insert(tick, state.state_hash());
        })?;
        if now >= 16 {
            settled.push(hashes[&(now - 16)]);
        }
    }
    let state = cast.client.game.simulation();
    Ok(Played {
        hashes: hashes.into_values().collect(),
        settled,
        sounds: cast.log.counts(),
        score: state.score(cast.peer),
        rollbacks: cast.client.game.rollbacks(),
    })
}

#[test]
fn late_packets_give_the_game_of_packets_on_time() -> Result<()> {
    let on_time = play(|_| Some(0))?;
    assert_eq!(on_time.rollbacks.count, 0);
    assert_eq!(on_time.score, 1, "the remote player takes the pickup");
    assert_eq!(on_time.sounds[0], 1);
    assert!(
        on_time.sounds[1] >= 4 && on_time.sounds[2] >= 4,
        "{:?}",
        on_time.sounds
    );
    // The packets matter: without them the game is another one.
    let silent = play(|_| None)?;
    assert_ne!(silent.hashes[30], on_time.hashes[30]);
    assert_eq!(silent.score, 0);

    for seed in [1, 5, 99, 2026, 77, 4242] {
        let mut next = lcg(seed);
        let late = play(|_| Some(next(17)))?;
        assert!(
            late.rollbacks.count > 20,
            "seed {seed}: {:?}",
            late.rollbacks
        );
        assert_eq!(late.rollbacks.deepest, 16);
        assert_eq!(late.rollbacks.refused, 0);
        assert_eq!(
            late.settled,
            on_time.hashes[..late.settled.len()],
            "seed {seed}"
        );
        assert_eq!(late.hashes, on_time.hashes, "seed {seed}");
        assert_eq!(late.score, 1);
        // No sound twice. One whose tick is more than 8 ticks old when it
        // turns out to have happened is left out, as before rollback.
        for (late, on_time) in late.sounds.iter().zip(on_time.sounds) {
            assert!(*late <= on_time, "seed {seed}: {:?}", late);
        }
        println!(
            "seed {seed}: {:?}; sounds (pickup, jump, land) {:?}, on time {:?}",
            late.rollbacks, late.sounds, on_time.sounds
        );
    }
    Ok(())
}

#[test]
fn sounds_of_ticks_run_again_play_once() -> Result<()> {
    // Up to 8 ticks late, a sound that turns out to have happened is still
    // due. The take-offs are the keyboard player's (ticks 9, 23, 47: kept
    // samples, the same event in every run of the tick) and the remote
    // player's (they appear when the packet comes). Every one plays once,
    // although its tick ran up to 8 times.
    let on_time = play(|_| Some(0))?;
    assert!(on_time.sounds[1] >= 4);
    for seed in [3, 8, 21, 34] {
        let mut next = lcg(seed);
        let late = play(|_| Some(next(8)))?;
        assert!(late.rollbacks.ticks_rerun > 150, "{:?}", late.rollbacks);
        assert_eq!(late.hashes, on_time.hashes);
        // The pickup and the landings come a few ticks earlier or later
        // while a packet is missing; they are heard once all the same.
        assert_eq!(late.sounds, on_time.sounds, "seed {seed}");
    }
    Ok(())
}

#[test]
fn a_packet_sixteen_ticks_late_counts_and_one_seventeen_late_does_not() -> Result<()> {
    let on_time = play(|_| Some(0))?;
    let edge = play(|tick| Some(if tick == 12 { 16 } else { 0 }))?;
    assert_eq!(edge.rollbacks.deepest, 16);
    assert_eq!(edge.hashes, on_time.hashes);

    // The take-off of tick 12 comes 17 ticks late: refused. The game is
    // the one in which that packet was lost, from the first tick on.
    let lost = play(|tick| (tick != 12).then_some(0))?;
    let beyond = play(|tick| Some(if tick == 12 { 17 } else { 0 }))?;
    assert_eq!(beyond.rollbacks.refused, 1);
    assert_eq!(beyond.rollbacks.count, 0);
    assert_eq!(beyond.hashes, lost.hashes);
    assert_ne!(lost.hashes[20], on_time.hashes[20]);
    Ok(())
}

#[test]
fn the_same_packet_twice_runs_nothing_again() -> Result<()> {
    let mut cast = cast()?;
    for now in 0..30 {
        cast.remote.receive(now, &wish(now).encode())?;
        cast.client.advance(Duration::from_millis(16), |_, _| {})?;
    }
    let before = cast.client.game.simulation().state_hash();
    for tick in 20..30 {
        cast.remote.receive(tick, &wish(tick).encode())?;
    }
    cast.client
        .advance(Duration::ZERO, |_, _| panic!("no tick is due"))?;
    assert_eq!(cast.client.game.rollbacks().count, 0);

    // A different goal for a past tick: settled at once, before any new tick.
    cast.remote
        .receive(25, &Locomotion::walking(0, -127).encode())?;
    let mut again = vec![];
    cast.client
        .advance(Duration::ZERO, |tick, _| again.push(tick))?;
    assert_eq!(again, [25, 26, 27, 28, 29]);
    assert_eq!(cast.client.game.next_tick(), 30);
    assert_ne!(cast.client.game.simulation().state_hash(), before);
    Ok(())
}

#[test]
fn a_burst_after_a_stall_counts_except_what_is_too_old() -> Result<()> {
    // Control: the burst's oldest packet is 16 late, so all of it counts.
    let on_time = play(|_| Some(0))?;
    let stall = |first: u64| {
        move |tick: u64| {
            let end = 37;
            Some(if (first..=end).contains(&tick) {
                end - tick
            } else {
                0
            })
        }
    };
    assert_eq!(play(stall(21))?.hashes, on_time.hashes, "16 late");

    // One tick longer: only the packet of tick 20 is too old.
    let lost = play(|tick| (tick != 20).then_some(0))?;
    let burst = play(stall(20))?;
    println!("{:?}", burst.rollbacks);
    assert_eq!(burst.rollbacks.refused, 1);
    assert_eq!(burst.hashes, lost.hashes, "17 late");
    Ok(())
}

#[test]
fn one_players_old_packet_does_not_hold_back_another_players() -> Result<()> {
    let run = |old_packet: bool| -> Result<u64> {
        let mut cast = cast()?;
        let other = Remote::<Locomotion>::default();
        cast.client.sources.possess(cast.bot, other.clone());
        for now in 0..60 {
            if now == 40 {
                if old_packet {
                    other.receive(23, &wish(23).encode())?; // 17 late
                }
                cast.remote.receive(35, &wish(35).encode())?; // 5 late
            }
            cast.client.advance(Duration::from_millis(16), |_, _| {})?;
        }
        Ok(cast.client.game.simulation().state_hash())
    };
    assert_eq!(run(true)?, run(false)?);
    Ok(())
}
