//! Where an entity is, for the question which server owns it.

use latch_core::ecs::Component;
use latch_core::{LevelBox, Position};

/// The ground an entity covers, in engine units. Its owner is the server of
/// the cell its centre is in; servers near any part of it get a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub z: i32,
    /// How far it reaches from its centre along x and z.
    pub reach: [i32; 2],
}

impl Place {
    pub const fn point(x: i32, z: i32) -> Self {
        Self {
            x,
            z,
            reach: [0; 2],
        }
    }
}

/// A component that says where its entity is. Two moving bodies need no
/// `reach` of their own if the margin of the border counts it.
pub trait Placed: Component + Copy {
    fn place(&self) -> Place;
}

impl Placed for Position {
    fn place(&self) -> Place {
        Place::point(self.x, self.z)
    }
}

/// A floor may lie in many cells: whoever is near any part of it needs it.
impl Placed for LevelBox {
    fn place(&self) -> Place {
        let (centre, [x, _, z]) = self.extent();
        Place {
            x: centre.x,
            z: centre.z,
            reach: [x, z],
        }
    }
}
