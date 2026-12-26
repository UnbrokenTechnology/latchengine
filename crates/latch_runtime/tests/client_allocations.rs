//! A client that has warmed up asks for no memory in a tick: it reads its
//! devices, sends their goals, and prepares the picture and the sound of the
//! state that came back. The graphics library is not counted here.

use latch_audio::Mixer;
use latch_net::in_process;
use latch_runtime::*;
use std::alloc::{GlobalAlloc, Layout, System as Heap};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Counting;
thread_local!(static COUNT: Cell<usize> = const { Cell::new(0) });

fn count() {
    let _ = COUNT.try_with(|c| c.set(c.get() + 1));
}

// SAFETY: every call goes to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's promise, passed on.
        unsafe { Heap.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: the caller's promise, passed on.
        unsafe { Heap.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller's promise, passed on.
        unsafe { Heap.realloc(at, layout, size) }
    }
}

#[global_allocator]
static HEAP: Counting = Counting;

/// Players that walk, run into each other and jump, pickups that are taken,
/// a door that slides and a score that changes: all that a client shows.
struct Stage {
    authority: Authority,
    player: Player,
    start: Instant,
    tick: u64,
}

const HERO: Key = Key(3);
const DOOR: Key = Key(90);

fn door(offset: f64) -> LevelBox {
    LevelBox::metres([9., 1., offset - 4.], [0.4, 2., 1.5]).unwrap()
}

impl Stage {
    fn new(output: impl Output + 'static) -> Self {
        let mut room = Room::new(60., 10., 60.).unwrap();
        room.platform((0., -0.25, 0.), (60., 0.5, 60.), 0x69db84)
            .unwrap();
        room.platform((0., 0.1, 6.), (6., 0.2, 2.), 0x4dabf7)
            .unwrap();
        assert_eq!(room.walking_player(0xffad26).unwrap(), HERO);
        let mut client = room.client;
        client.show_score(HERO);
        let settings = CharacterSettings::default();
        for i in 0..12u64 {
            let bot = Key(50 + i);
            let row = [-3., -6., 6.][i as usize % 3];
            let at = Position::metres(i as f64 - 6., settings.height / 2. + 0.2, row);
            client
                .game
                .spawn(bot, settings.at(at.unwrap()).unwrap())
                .unwrap();
            client.scene.walker(bot, 0.91, 0x845ef7).unwrap();
            if i == 0 {
                let hop = Locomotion {
                    jump: Jump::TAKE_OFF,
                    ..Default::default()
                };
                let hop = client.devices.bind(KeyCode::KeyR, hop);
                client.sources.possess(bot, hop);
                continue;
            }
            client.sources.possess(
                bot,
                ai(|_, state| {
                    let phase = state.tick_number() / 50 % 4;
                    let (x, z) = [(100, 0), (0, 100), (-100, 0), (0, -100)][phase as usize];
                    Locomotion::walking(x, z)
                }),
            );
        }
        client.game.spawn_box(DOOR, door(0.)).unwrap();
        client.cues.output(output);
        let (server_end, client_end) = in_process::pair();
        let (mut authority, player) = client.split(server_end, client_end);
        authority.publish();
        Self {
            authority,
            player,
            start: Instant::now(),
            tick: 0,
        }
    }

    /// The part of the server, and what the hands on the keyboard do.
    fn server(&mut self) {
        use KeyCode::*;
        if self.tick > 0 {
            self.authority.step().unwrap();
        }
        self.tick += 1;
        let devices = &mut self.player.devices;
        match self.tick % LOOP {
            1 => devices.key(KeyD, true),
            20 => devices.key(Space, true),
            24 => devices.key(Space, false),
            60 => devices.key(KeyR, true),
            70 => devices.key(KeyR, false),
            99 => devices.key(KeyD, false),
            101 => devices.key(KeyA, true),
            130 => devices.key(Space, true),
            131 => devices.key(Space, false),
            199 => devices.key(KeyA, false),
            _ => {}
        }
        let game = &mut self.authority.game;
        if self.tick % LOOP == 5 {
            // In the player's way.
            let hero = game.get::<Position>(HERO).unwrap();
            for i in 0..3u64 {
                let ahead = Position::metres(1. + i as f64 * 0.5, 0., 0.).unwrap();
                let at = Position {
                    x: hero.x + ahead.x,
                    ..hero
                };
                let key = Key(1000 + self.tick * 4 + i);
                game.spawn(key, Pickup { points: 1 }.at(at)).unwrap();
            }
        }
        let place = (self.tick % LOOP).abs_diff(LOOP / 2) as f64 * 0.02;
        game.input(DOOR, door(place));
    }

    fn client(&mut self) {
        let now = self.start + Duration::from_millis(16 * self.tick);
        self.player.update(now, |_| {}).unwrap();
    }
}
const LOOP: u64 = 200;

/// Plays what it is given, as the thread of a sound device would.
struct Speaker {
    mixer: Mixer,
    heard: Rc<Cell<usize>>,
}
impl Output for Speaker {
    fn play(&mut self, sound: Play) -> bool {
        self.heard.set(self.heard.get() + 1);
        for _ in 0..768 {
            self.mixer.next_frame();
        }
        self.mixer.play(sound)
    }
}

/// Requests of the client after a warm-up, updating once every `every` ticks.
fn requests(every: u64) -> usize {
    let heard = Rc::new(Cell::new(0));
    let mut stage = Stage::new(Speaker {
        mixer: Mixer::new(48_000),
        heard: heard.clone(),
    });
    let (mut requests, mut taken) = (0, 0);
    for tick in 0..112 * LOOP {
        if tick == 12 * LOOP {
            taken = stage.player.state().score(HERO);
            heard.set(0);
        }
        stage.server();
        if tick % every == 0 {
            let before = COUNT.get();
            stage.client();
            if tick >= 12 * LOOP {
                requests += COUNT.get() - before;
            }
        }
    }
    let taken = stage.player.state().score(HERO) - taken;
    assert!(taken >= 15, "only {taken} pickups");
    assert!(heard.get() >= 50, "only {} sounds", heard.get());
    let late = stage.authority.game.rollbacks().count;
    assert_eq!(late > 0, every > 1);
    requests
}

#[test]
fn a_warm_client_asks_for_no_memory() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    pool.unwrap().install(|| {
        // Every tick, and as a window that is too slow does.
        for every in [1, 3, 9] {
            assert_eq!(requests(every), 0, "an update every {every} ticks");
        }
    });
}
