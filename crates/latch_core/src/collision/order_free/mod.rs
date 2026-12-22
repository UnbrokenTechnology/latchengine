//! Order-free solve: every relation ("these two touch") is solved from the
//! previous pass, so no visiting order exists that could change the result.
//!
//! The default solver sweeps grains one after another (Gauss-Seidel): a push
//! can cross a whole pile in one sweep, and the answer depends on the order
//! and on where regions are cut. Here a pass reads only the state the pass
//! before it left, pushes are summed as integers, and ties go by [`Key`]. So
//!
//! * any order of entities, relations or threads gives the same bits, and
//! * influence travels one neighbour per pass. A server that holds copies of
//!   the entities within the copy distance (including impacts) computes exactly
//!   what one server holding everything would, for every entity it owns.
//!
//! See `docs/order-free-solver.md`.
//!
//! [`Key`]: crate::scheduler::Key

mod active;
mod body;
mod cell_order;
mod gather;
mod impact;
mod light_body;
mod link_groups;
mod link_solve;
mod memory;
mod pair_grid;
mod pair_pass;
mod pair_push;
#[cfg(feature = "tick_profile")]
pub mod profile;
mod record;
mod relations;
mod solver;
mod tick;
mod wake;

pub(crate) use impact::copy_hops;
pub(crate) use memory::TickMemory;
pub(crate) use tick::OrderFreeTick;
