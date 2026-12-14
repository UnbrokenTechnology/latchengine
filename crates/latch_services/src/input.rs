//! Device-independent commands. Record one value for each simulation tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
    MoveLeft = 1,
    MoveRight = 2,
    Jump = 4,
    Forward = 8,
    Backward = 16,
}

/// Four bytes, including both edges of a tap even when the button is already up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Actions {
    /// Quantised world-space intent. Forward at zero yaw is negative Z.
    pub move_x: i8,
    pub move_z: i8,
    // Five buttons, each with held, press and release bits.
    flags: u16,
}
latch_core::define_component!(Actions, "latch.WorldActions");

impl Actions {
    pub fn held(self, a: Action) -> bool {
        self.flags & a as u16 != 0
    }
    pub fn pressed(self, a: Action) -> bool {
        self.flags & ((a as u16) << 5) != 0
    }
    pub fn released(self, a: Action) -> bool {
        self.flags & ((a as u16) << 10) != 0
    }
    pub fn set(&mut self, a: Action, down: bool) {
        if self.held(a) == down {
            return;
        }
        let bit = a as u16;
        self.flags ^= bit;
        self.flags |= bit << if down { 5 } else { 10 };
    }
    pub fn take_tick(&mut self) -> Self {
        let tick = *self;
        self.flags &= 31;
        tick
    }
    pub fn walking(x: i8, z: i8) -> Self {
        Self {
            move_x: x,
            move_z: z,
            ..Self::default()
        }
    }
}

/// Legacy unquantized axes. Use Actions for simulation and replay.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputState {
    pub move_x: f32,
    pub move_y: f32,
}
