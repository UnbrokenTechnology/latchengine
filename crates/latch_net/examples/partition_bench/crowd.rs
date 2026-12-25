//! The crowd: bodies spread out, meet in one place, stay and go home again.
//! Whole numbers only; a body's next place depends on seed, tick and key.

use latch_core::math::Rng;
use latch_net::cell::CELL_METRES;

pub const METRE: i32 = 100_000;
/// Side of the world: 16 x 16 cells of the engine's 192 m.
pub const WORLD: i32 = 16 * CELL_METRES * METRE;
/// The crowd sets off at this tick.
pub const GO: u64 = 1_000;
/// Ticks everybody stays once the crowd stands, and ticks measured after
/// they are home: 48 s each.
pub const STAY: u64 = 3_000;
pub const AFTER: u64 = 3_000;
/// Farthest a body moves in a tick: 12.5 m/s.
pub const FASTEST: i32 = 20_000;
/// Slowest traveller (10 m/s), and walking about on the spot (2 m/s).
const SLOWEST: i32 = 16_000;
const STROLL: i32 = 3_200;
/// A body this near its place has arrived.
const THERE: i64 = 6 * METRE as i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Body {
    pub key: u64,
    pub at: [i32; 2],
    pub home: [i32; 2],
    /// Its place in the crowd; `None` for the fifth that does not go.
    pub slot: Option<[i32; 2]>,
}

/// What the whole world knows about the event.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub seed: u64,
    pub centre: [i32; 2],
    pub radius: i64,
    /// When all start for home. Known once the crowd stands.
    pub leave: u64,
}

/// One random number for a combination of numbers, the same everywhere.
pub fn hash(numbers: &[u64]) -> u64 {
    let next = |hash: u64, &n: &u64| Rng::new(hash ^ n).next_u64();
    numbers.iter().fold(0, next)
}

fn draw(seed: u64, key: u64, epoch: u64, salt: u64, below: u64) -> i32 {
    ((hash(&[seed, epoch, salt, key]) >> 16) % below) as i32
}

/// `count` bodies at home, four fifths of which will join the crowd. The
/// crowd stands one body to the square metre around a point at most 384 m
/// (along x and z) from the middle of the world.
pub fn spawn(count: u64, seed: u64) -> (Plan, Vec<Body>) {
    let centre = [1, 2]
        .map(|salt| WORLD / 2 - 384 * METRE + draw(seed, u64::MAX, 0, salt, 768 * METRE as u64));
    let joining = (count * 4 / 5) as i64;
    let unit = i64::from(METRE);
    let radius = (joining * unit / 355 * 113 * unit).isqrt();
    let edge = 4 * METRE;
    let body = |key: u64| {
        let place = |salt| edge + draw(seed, key, 0, salt, (WORLD - 2 * edge) as u64);
        let home = [place(3), place(4)];
        let slot = (!key.is_multiple_of(5)).then(|| {
            let offset = |salt| i64::from(draw(seed, key, 0, salt, 2 * radius as u64 + 1)) - radius;
            (5u64..)
                .step_by(2)
                .map(|salt| [offset(salt), offset(salt + 1)])
                .find(|[x, z]| x * x + z * z <= radius * radius)
                .map(|[x, z]| [centre[0] + x as i32, centre[1] + z as i32])
                .expect("three of four draws are in the circle")
        });
        Body {
            key,
            at: home,
            home,
            slot,
        }
    };
    let plan = Plan {
        seed,
        centre,
        radius,
        leave: u64::MAX,
    };
    (plan, (0..count).map(body).collect())
}

fn squared(a: [i32; 2], b: [i32; 2]) -> i64 {
    let [x, z] = [0, 1].map(|i| i64::from(a[i]) - i64::from(b[i]));
    x * x + z * z
}

impl Plan {
    /// Where `body` is after tick `tick`.
    pub fn step(&self, tick: u64, body: &Body) -> [i32; 2] {
        // Nobody reacts at once: up to 4.8 s.
        let late = draw(self.seed, body.key, 0, 3, 300) as u64;
        let away = tick >= GO + late && tick < self.leave.saturating_add(late);
        let place = if away {
            body.slot.unwrap_or(body.home)
        } else {
            body.home
        };
        let (goal, pace) = if squared(body.at, place) > THERE * THERE {
            let extra = draw(self.seed, body.key, 0, 4, (FASTEST - SLOWEST) as u64);
            (place, SLOWEST + extra)
        } else {
            // A new spot within 3 m every 2 s, not all in the same tick.
            let epoch = (tick + body.key % 128) >> 7;
            let near = |salt| draw(self.seed, body.key, epoch, salt, 6 * METRE as u64) - 3 * METRE;
            ([place[0] + near(1), place[1] + near(2)], STROLL)
        };
        let far = squared(body.at, goal).isqrt();
        if far <= i64::from(pace) {
            return goal;
        }
        [0, 1].map(|i| {
            let way = i64::from(goal[i]) - i64::from(body.at[i]);
            body.at[i] + (way * i64::from(pace) / far) as i32
        })
    }

    pub fn in_crowd(&self, at: [i32; 2]) -> bool {
        let reach = self.radius + THERE;
        squared(at, self.centre) <= reach * reach
    }

    pub fn is_home(body: &Body) -> bool {
        squared(body.at, body.home) <= THERE * THERE
    }
}
