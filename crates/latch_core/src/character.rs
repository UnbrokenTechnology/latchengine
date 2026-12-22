//! Deterministic character motion. Issue velocity before level::movement.
use crate::{
    ecs::EntityBuilder,
    level::LevelError,
    scheduler::{SimError, System},
    time::TICK_DURATION,
    units::{UnitError, UNITS_PER_METRE},
    Body, Game, Key, Position, Velocity,
};

mod walker;
pub use walker::{flat_motor, Walker, WalkerError};

/// World-space strength in each horizontal direction. Jump is independent
/// of movement. Both goals can be issued by any source.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Locomotion {
    pub move_x: i8,
    pub move_z: i8,
    pub jump: Jump,
}
crate::define_component!(
    Locomotion {
        move_x,
        move_z,
        jump
    },
    "latch.Locomotion"
);

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Jump(u8);
// SAFETY: a transparent `u8`; every value is a valid set of flags.
unsafe impl crate::ecs::RawField for Jump {}
impl Jump {
    pub const NONE: Self = Self(0);
    pub const TAKE_OFF: Self = Self(1);
    pub const SUSTAIN: Self = Self(2);
    pub const TAKE_OFF_AND_SUSTAIN: Self = Self(3);
    pub fn requests_takeoff(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn sustains_ascent(self) -> bool {
        self.0 & 2 != 0
    }
}
impl Locomotion {
    pub fn walking(x: i8, z: i8) -> Self {
        Self {
            move_x: x,
            move_z: z,
            jump: Jump::NONE,
        }
    }
    pub fn encode(self) -> [u8; 3] {
        [self.move_x as u8, self.move_z as u8, self.jump.0]
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let &[x, z, jump @ 0..=3] = bytes else {
            return None;
        };
        Some(Self {
            move_x: x as i8,
            move_z: z as i8,
            jump: Jump(jump),
        })
    }
    /// Horizontal displacement at the given integer speed. Round length up
    /// so quantisation cannot make diagonals faster than straight movement.
    pub fn at_speed(self, speed: i32) -> Velocity {
        let (x, z) = (i64::from(self.move_x), i64::from(self.move_z));
        let norm = 1 + ((x * x + z * z).max(127 * 127) * 1_000_000 - 1).isqrt();
        let step = |v| (v * i64::from(speed) * 1000 / norm) as i32;
        Velocity::new(step(x), 0, step(z))
    }
}

/// Authored once in metres and seconds. Acceleration and braking are m/s².
/// Height includes both caps. Position is the centre of the capsule.
#[derive(Debug, Clone, Copy)]
pub struct CharacterSettings {
    pub speed: f64,
    pub acceleration: f64,
    pub braking: f64,
    pub air_acceleration: f64,
    pub air_braking: f64,
    pub jump_height: f64,
    pub time_to_apex: f64,
    pub coyote_time: f64,
    pub jump_buffer: f64,
    /// Maximum downward speed in m/s, including deliberate downward impulses.
    pub fall_speed: f64,
    pub radius: f64,
    pub height: f64,
    pub step_height: f64,
    /// Optional world Y below which the actor returns to its spawn point.
    pub return_below: Option<f64>,
}
impl Default for CharacterSettings {
    fn default() -> Self {
        Self {
            speed: 4.,
            acceleration: 32.,
            braking: 40.,
            air_acceleration: 14.,
            air_braking: 8.,
            jump_height: 1.5,
            time_to_apex: 0.4,
            coyote_time: 0.096,
            jump_buffer: 0.128,
            fall_speed: 24.,
            radius: 0.32,
            height: 1.8,
            step_height: 0.3,
            return_below: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CharacterError {
    #[error(transparent)]
    Units(#[from] UnitError),
    #[error(transparent)]
    Level(#[from] LevelError),
    #[error("invalid or unrepresentable character {0}")]
    Setting(&'static str),
    #[error(transparent)]
    Simulation(#[from] SimError),
}

/// Integer settings shared by the standard system and custom motors.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motor {
    speed: i32,
    acceleration: i32,
    braking: i32,
    air_acceleration: i32,
    air_braking: i32,
    launch: i32,
    gravity: i32,
    /// Pre-sweep limit. Even a deliberate dive is capped so the next
    /// gravity step takes it to at most the configured fall speed.
    max_down: i32,
    grace: u16,
    buffer: u16,
}
crate::define_component!(
    Motor {
        speed,
        acceleration,
        braking,
        air_acceleration,
        air_braking,
        launch,
        gravity,
        max_down,
        grace,
        buffer
    },
    "latch.Motor"
);

/// Every field is part of the actor's snapshot and state hash.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JumpState {
    pub grace_left: u16,
    pub buffer_left: u16,
    requesting: u16,
    pub air_jumps_used: u16,
    // Zero means release has no claim on the current velocity.
    expected_jump_speed: i32,
}
crate::define_component!(
    JumpState {
        grace_left,
        buffer_left,
        requesting,
        air_jumps_used,
        expected_jump_speed
    },
    "latch.JumpState"
);

impl CharacterSettings {
    pub fn at(self, centre: Position) -> Result<EntityBuilder, CharacterError> {
        use CharacterError::Setting;
        let dt = TICK_DURATION.as_secs_f64();
        let ticks = |seconds: f64| {
            let t = (seconds / dt).round();
            if seconds < 0. || !(0.0..=u16::MAX as f64).contains(&t) {
                return Err(Setting("duration"));
            }
            Ok(t as u16)
        };
        let scale = f64::from(UNITS_PER_METRE) * dt * dt;
        let rate = |value: f64| {
            let units = (value * scale).round();
            if value < 0. || !(0.0..=i32::MAX as f64).contains(&units) {
                return Err(Setting("acceleration"));
            }
            Ok(units as i32)
        };
        let n = i64::from(ticks(self.time_to_apex)?);
        let h = i64::from(Position::metres(0., self.jump_height, 0.)?.y);
        if n == 0 || h <= 0 {
            return Err(Setting("jump height or time to apex"));
        }
        // The sweep subtracts gravity before movement. The n rising steps
        // therefore cover g*(n + ... + 1) integer units.
        let sum = n * (n + 1) / 2;
        let gravity = (h + sum / 2) / sum;
        let launch = i32::try_from(gravity * (n + 1)).map_err(|_| Setting("jump velocity"))?;
        let speed = Velocity::metres_per_second(self.speed, self.fall_speed, 0.)?;
        if gravity == 0 || gravity > i64::from(speed.y) || self.speed < 0. {
            return Err(Setting("speed or jump arc"));
        }
        let body = Body::capsule(self.radius, self.height)?
            .with_step_height(self.step_height)?
            .with_gravity(-(gravity as f64) / scale)?;
        let motor = Motor {
            speed: speed.x,
            acceleration: rate(self.acceleration)?,
            braking: rate(self.braking)?,
            air_acceleration: rate(self.air_acceleration)?,
            air_braking: rate(self.air_braking)?,
            launch,
            gravity: gravity as i32,
            max_down: gravity as i32 - speed.y,
            grace: ticks(self.coyote_time)?,
            buffer: ticks(self.jump_buffer)?,
        };
        let actor = EntityBuilder::new()
            .with(centre)
            .with(Velocity::default())
            .with(body)
            .with(motor)
            .with(JumpState::default())
            .with(Locomotion::default());
        if let Some(y) = self.return_below {
            let limit = Position::metres(0., y, 0.)?.y;
            if limit >= centre.y {
                return Err(Setting("return height"));
            }
            Ok(actor.with(FallReturn {
                body,
                centre,
                limit,
            }))
        } else {
            Ok(actor)
        }
    }
}
impl Game {
    pub fn spawn_character(&mut self, key: Key, centre: Position) -> Result<(), CharacterError> {
        Ok(self.spawn(key, CharacterSettings::default().at(centre)?)?)
    }
}

impl Motor {
    /// One tick of intent to desired velocity. The sweep owns gravity,
    /// ground transitions, steps and collision response. Returns true on takeoff.
    pub fn drive(
        self,
        goal: Locomotion,
        supported: bool,
        state: &mut JumpState,
        v: &mut Velocity,
        air_jumps: u16,
    ) -> bool {
        let target = goal.at_speed(self.speed);
        let rate = match (supported, target.x == 0 && target.z == 0) {
            (true, false) => self.acceleration,
            (true, true) => self.braking,
            (false, false) => self.air_acceleration,
            (false, true) => self.air_braking,
        };
        let dx = i128::from(target.x) - i128::from(v.x);
        let dz = i128::from(target.z) - i128::from(v.z);
        let distance = dx * dx + dz * dz;
        let rate = i128::from(rate);
        if distance <= rate * rate {
            v.x = target.x;
            v.z = target.z;
        } else {
            let length = 1 + (distance - 1).isqrt();
            v.x = (i128::from(v.x) + dx * rate / length) as i32;
            v.z = (i128::from(v.z) + dz * rate / length) as i32;
        }
        let fresh = goal.jump.requests_takeoff() && state.requesting == 0;
        state.requesting = u16::from(goal.jump.requests_takeoff());
        if supported {
            state.grace_left = self.grace;
            state.air_jumps_used = 0;
        }
        // Support describes the previous sweep. A launch from the floor
        // or during grace wins over a simultaneous request and spends grace.
        let can_jump = supported || state.grace_left > 0;
        if v.y > 0 && can_jump {
            state.grace_left = 0;
            state.buffer_left = 0;
            state.expected_jump_speed = 0;
            return false;
        }
        let continuing_jump = v.y > 0 && v.y == state.expected_jump_speed;
        let sustain = goal.jump.sustains_ascent();
        let takeoff_speed = if sustain {
            self.launch
        } else {
            self.launch / 2
        };
        let jump = v.y < takeoff_speed
            && (fresh || state.buffer_left > 0)
            && (can_jump || state.air_jumps_used < air_jumps);
        if jump {
            if !can_jump {
                state.air_jumps_used += 1;
            }
            state.grace_left = 0;
            state.buffer_left = 0;
            v.y = takeoff_speed;
        } else {
            if !supported {
                state.grace_left = state.grace_left.saturating_sub(1);
            }
            state.buffer_left = if fresh {
                self.buffer
            } else {
                state.buffer_left.saturating_sub(1)
            };
        }
        // Only an uninterrupted controller arc can be shortened. A release,
        // impact or replacement velocity ends that permission for this jump.
        if continuing_jump && !sustain {
            v.y = v.y.min(takeoff_speed);
        }
        state.expected_jump_speed = if sustain && (jump || continuing_jump) {
            (v.y - self.gravity).max(0)
        } else {
            0
        };
        v.y = v.y.max(self.max_down);
        jump
    }
}

pub fn controller() -> System {
    controller_reporting_takeoff(|motor, goal, supported, state, velocity| {
        motor.drive(goal, supported, state, velocity, 0)
    })
}

/// Build a system from a per-actor rule. Keep the rule deterministic and
/// store changing state on the actor. Call Motor::drive to reuse the defaults.
pub fn controller_with(
    rule: impl Fn(Motor, Locomotion, bool, &mut JumpState, &mut Velocity) + Send + Sync + 'static,
) -> System {
    controller_reporting_takeoff(move |motor, goal, supported, state, velocity| {
        rule(motor, goal, supported, state, velocity);
        false
    })
}

/// For custom rules that can identify a takeoff. Return true to emit Jumped.
pub fn controller_reporting_takeoff(
    rule: impl Fn(Motor, Locomotion, bool, &mut JumpState, &mut Velocity) -> bool
        + Send
        + Sync
        + 'static,
) -> System {
    System::new("character")
        .reads::<Motor>()
        .reads::<Locomotion>()
        .reads::<Body>()
        .writes::<JumpState>()
        .writes::<Velocity>()
        .each(move |rows| {
            let goals = rows.read::<Locomotion>()?;
            let settings = rows.read::<Motor>()?;
            let body = rows.read::<Body>()?;
            let jumps = rows.write::<JumpState>()?;
            for (i, v) in rows.write::<Velocity>()?.iter_mut().enumerate() {
                let jumped = rule(
                    settings[i],
                    goals[i],
                    body[i].is_supported(),
                    &mut jumps[i],
                    v,
                );
                crate::feedback::motion(
                    rows,
                    i,
                    jumped,
                    body[i].is_supported(),
                    v.y,
                    settings[i].gravity,
                )?;
            }
            Ok(())
        })
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FallReturn {
    body: Body,
    centre: Position,
    limit: i32,
}
crate::define_component!(
    FallReturn {
        body,
        centre,
        limit
    },
    "latch.FallReturn"
);

impl FallReturn {
    /// A scene can snap on the next tick when this rule is installed.
    pub fn pending(self, position: Position) -> bool {
        position.y < self.limit
    }
}

/// Optional course rule. Run before the controller so a missed platform
/// cannot leave an actor falling forever or carrying a buffered jump home.
pub fn return_after_fall() -> System {
    System::new("return after fall")
        .reads::<FallReturn>()
        .writes::<Body>()
        .writes::<JumpState>()
        .writes::<Velocity>()
        .writes::<Position>()
        .each(|rows| {
            let starts = rows.read::<FallReturn>()?;
            let body = rows.write::<Body>()?;
            let jumps = rows.write::<JumpState>()?;
            let velocity = rows.write::<Velocity>()?;
            for (i, p) in rows.write::<Position>()?.iter_mut().enumerate() {
                if starts[i].pending(*p) {
                    *p = starts[i].centre;
                    body[i] = starts[i].body;
                    jumps[i] = JumpState::default();
                    velocity[i] = Velocity::default();
                }
            }
            Ok(())
        })
}
