use crate::ecs::Component;

/// A component with a discrete value to look entities up by, such as a
/// faction. [`InvertedIndex`](super::InvertedIndex) lists the entities of
/// each value.
pub trait Attribute: Component {
    fn attribute(&self) -> u64;
}
