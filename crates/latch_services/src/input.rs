//! Device-independent commands. Record one value for each simulation tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
    MoveLeft = 1,
    MoveRight = 2,
    Jump = 4,
}

/// Four bytes, including both edges of a tap even when the button is already up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Actions {
    /// Signed horizontal intent from -127 to 127.
    pub move_x: i8,
    held: u8,
    pressed: u8,
    released: u8,
}
latch_core::define_component!(Actions, "latch.Actions");

impl Actions {
    pub fn held(self, action: Action) -> bool {
        self.held & action as u8 != 0
    }
    pub fn pressed(self, action: Action) -> bool {
        self.pressed & action as u8 != 0
    }
    pub fn released(self, action: Action) -> bool {
        self.released & action as u8 != 0
    }

    /// Update the combined strength of all bindings for one action.
    pub fn set(&mut self, action: Action, down: bool) {
        let bit = action as u8;
        if down {
            self.pressed |= bit & !self.held;
            self.held |= bit;
        } else {
            self.released |= bit & self.held;
            self.held &= !bit;
        }
    }

    pub fn take_tick(&mut self) -> Self {
        let tick = *self;
        self.pressed = 0;
        self.released = 0;
        tick
    }
}

/// Legacy unquantized axes. Use Actions for simulation and replay.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputState {
    pub move_x: f32,
    pub move_y: f32,
}
