//! Which wall faces carry weight, and who stands on them.

use super::SphereParams;

/// True when a grain (or the lowest and highest corner of a group of
/// grains) stands on a wall face that gravity pushes it against, within
/// `slack` units. Side walls carry nothing: they have no friction.
pub(crate) fn stands_on_wall(
    lo: [i32; 3],
    hi: [i32; 3],
    params: &SphereParams,
    slack: i32,
) -> bool {
    (0..3).any(|a| match params.gravity[a].signum() {
        -1 => i64::from(lo[a]) <= i64::from(params.walls.min[a]) + i64::from(slack),
        1 => i64::from(hi[a]) >= i64::from(params.walls.max[a]) - i64::from(slack),
        _ => false,
    })
}
