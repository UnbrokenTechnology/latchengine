//! An authoritative game on its own thread and its own clock.

use latch_core::scheduler::{SimError, ROLLBACK_TICKS};
use latch_core::time::{tick_at, tick_start_ms};
use rayon::ThreadPoolBuilder;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{Builder, JoinHandle, Thread};
use std::time::{Duration, Instant};

mod authority;
pub use authority::{Authority, INPUT_AHEAD_TICKS};

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("the server's thread could not start: {0}")]
    Thread(#[from] std::io::Error),
    #[error(transparent)]
    Simulation(#[from] SimError),
    #[error("the server's thread panicked: {0}")]
    Panicked(String),
}

/// What a stopped server leaves behind.
pub struct Finished {
    pub authority: Authority,
    /// Ticks of wall time the game was held back because the machine could
    /// not run them in time (see [`Server`]).
    pub slipped: u64,
    /// Did it end because a neighbouring server ended? Nobody runs that
    /// server's cells any more, so this one cannot go on alone.
    pub neighbour_gone: bool,
}

struct Shared {
    stop: AtomicBool,
    /// Where the server sleeps between ticks, to be woken by `end`.
    sleeper: OnceLock<Thread>,
    next_tick: AtomicU64,
}

/// A running server.
///
/// Its tick comes from its clock (`ms >> 4` since it started) and it runs
/// every tick that is due, whatever clients, windows and displays do. A
/// machine too slow for the game gets behind; at more than 16 ticks the
/// server lets the wall time go instead of racing after it, so game time
/// slows down and no tick is skipped.
///
/// Stopping it, or dropping it, ends its thread before the call returns.
pub struct Server {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Result<Finished, SimError>>>,
}

impl Server {
    /// Run until stopped.
    pub fn start(authority: Authority) -> Result<Self, ServerError> {
        Self::launch(authority, None)
    }

    /// Run this many ticks and then end the connection.
    pub fn start_for(authority: Authority, ticks: u64) -> Result<Self, ServerError> {
        Self::launch(authority, Some(ticks))
    }

    fn launch(authority: Authority, ticks: Option<u64>) -> Result<Self, ServerError> {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            sleeper: OnceLock::new(),
            next_tick: AtomicU64::new(authority.game.next_tick()),
        });
        let seen = shared.clone();
        // Its own workers, and it runs on one of them: work handed in from
        // outside a pool goes through a queue that asks for memory now and
        // then. And a server that waits for another takes no thread from
        // the rest of the program.
        let workers = ThreadPoolBuilder::new()
            .thread_name(|n| format!("latch-server-{n}"))
            .build()
            .map_err(std::io::Error::other)?;
        let thread = Builder::new()
            .name("latch-server".into())
            .spawn(move || workers.install(|| run(authority, &seen, ticks)))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// The next tick the server will run.
    pub fn next_tick(&self) -> u64 {
        self.shared.next_tick.load(Ordering::Acquire)
    }

    /// Has it ended by itself: all its ticks run, or an error?
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// End after the tick being run, and return the game.
    pub fn stop(mut self) -> Result<Finished, ServerError> {
        match self.end() {
            Some(Ok(result)) => Ok(result?),
            Some(Err(panic)) => {
                let text = panic
                    .downcast_ref::<&str>()
                    .map(|text| text.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned());
                Err(ServerError::Panicked(text.unwrap_or_default()))
            }
            None => unreachable!("only stop and drop take the thread"),
        }
    }

    fn end(&mut self) -> Option<std::thread::Result<Result<Finished, SimError>>> {
        let thread = self.thread.take()?;
        self.shared.stop.store(true, Ordering::Release);
        if let Some(sleeper) = self.shared.sleeper.get() {
            sleeper.unpark();
        }
        Some(thread.join())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // An error has nowhere to go from here; `stop` returns it.
        let _ = self.end();
    }
}

fn run(
    mut authority: Authority,
    shared: &Shared,
    ticks: Option<u64>,
) -> Result<Finished, SimError> {
    let _ = shared.sleeper.set(std::thread::current());
    let first = authority.game.next_tick();
    let end = ticks.map_or(u64::MAX, |ticks| first.saturating_add(ticks));
    let start = Instant::now();
    let (mut slipped, mut neighbour_gone) = (0, false);
    authority.publish();
    while !shared.stop.load(Ordering::Acquire) && authority.game.next_tick() < end {
        let run = authority.game.next_tick() - first;
        // The clock says which tick should be next; it is read here only
        // and reaches no game state.
        let now = start.elapsed();
        let due = tick_at(now.as_millis() as u64) - slipped;
        if run >= due {
            let next = Duration::from_millis(tick_start_ms(run + slipped + 1));
            std::thread::park_timeout(next.saturating_sub(now));
            continue;
        }
        if due - run > ROLLBACK_TICKS {
            slipped += due - run - 1;
        }
        match authority.step() {
            Err(SimError::NeighbourGone) => {
                neighbour_gone = true;
                break;
            }
            result => result?,
        }
        let next = authority.game.next_tick();
        shared.next_tick.store(next, Ordering::Release);
    }
    // The game is kept for `stop`; its client need not wait for that.
    authority.disconnect();
    authority.game.leave()?;
    Ok(Finished {
        authority,
        slipped,
        neighbour_gone,
    })
}
