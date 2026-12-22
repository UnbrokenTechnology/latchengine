use crate::ecs::Component;
use crate::Position;

/// A component that says where its entity is, so that [`SpatialGrid`] and
/// [`Bvh`](super::Bvh) can index it. [`Position`] is one; a game with its
/// own position component implements this for it.
///
/// [`SpatialGrid`]: super::SpatialGrid
pub trait Located: Component {
    fn position(&self) -> Position;
}

impl Located for Position {
    #[inline]
    fn position(&self) -> Position {
        *self
    }
}
