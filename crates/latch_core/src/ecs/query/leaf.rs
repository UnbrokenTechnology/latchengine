use super::bounds::Bounds;
use super::Ray;
use crate::Key;

/// A shape at a place, as the [`Tree`](super::tree::Tree) stores it.
pub(super) trait Leaf: Copy + Default + Send + Sync {
    fn key(&self) -> Key;
    fn center(&self) -> [i32; 3];
    /// Holds every point of the shape (that is inside the world).
    fn bounds(&self) -> Bounds;
    /// First step of the ray, not before `from`, whose point is in the
    /// shape. The caller knows that no step before `from` is.
    fn first_hit(&self, ray: &Ray, from: i64) -> Option<i64>;
    /// Is any point of the shape within `reach` of `point`?
    fn touches(&self, point: [i32; 3], reach: i32) -> bool;
}
