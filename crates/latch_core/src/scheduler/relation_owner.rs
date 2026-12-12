use super::Key;

/// Which server owns a relation between the entities `a` and `b`, given
/// each one's key and owner: the owner of the endpoint with the smaller key.
///
/// Each server can compute it alone from what it already has (both
/// endpoints, one owned and one a border copy, each with its owner). It does
/// not flip when an entity wobbles across a border, only when the
/// smaller-key endpoint itself changes owner, and then the relation moves
/// with that entity.
pub fn relation_owner<S: Copy>(a: Key, owner_a: S, b: Key, owner_b: S) -> S {
    if a <= b {
        owner_a
    } else {
        owner_b
    }
}
