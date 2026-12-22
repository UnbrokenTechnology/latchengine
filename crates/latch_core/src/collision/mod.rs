//! Sphere collision resolver built on small per-region buffers.
//!
//! Each tick the resolver reads the current buffer, predicts every grain's
//! path (velocity plus gravity), sorts grains into cubic blocks of grid
//! cells, groups blocks into regions of about a thousand grains, and solves
//! each region in a buffer small enough to stay in cache: owned grains plus
//! a read-only halo of every grain whose path can come near them. Contacts
//! are swept: a pair is listed when the two paths (capsules) come within a
//! diameter plus a margin, and resolved at the moment of impact. Regions own disjoint grains, so they run in parallel; results
//! are written once to the next buffer. Nothing depends on thread
//! scheduling, so the result is the same for any thread count.
//!
//! `ResolverConfig::order_free` switches to a second solver whose result also
//! does not depend on storage order or on which server holds which grain; see
//! `order_free` and `docs/order-free-solver.md`.

mod block_grid;
mod box_walls;
mod capsule_distance;
mod cell_bins;
mod cluster_hits;
mod counting_sort;
mod disjoint_writer;
pub(crate) use disjoint_writer::DisjointWriter;
mod distance_link;
mod fallback_normal;
mod float_kernel;
mod floor_contact;
mod grain_components;
mod grain_envelope;
mod grain_motion;
mod grain_record;
mod grain_rows;
mod grain_snapshot;
mod grain_writeback;
mod join_sets;
mod locked_cluster;
mod locked_cruise;
mod locked_sleep;
mod motion_bounds;
mod order_free;
mod penetration;
mod real;
mod penetration_report;
mod region;
mod region_buffer;
mod region_contacts;
mod region_partition;
mod region_reach;
mod region_resolver;
mod region_solve;
mod region_window;
mod resolver_config;
mod resolver_error;
mod resolver_stats;
mod rest_check;
mod rest_state;
mod sleep_params;
mod sphere_body;
mod sphere_kernel;
mod sphere_params;
mod sweep_toi;
mod touch_links;
mod wake_boxes;
mod wake_marks;
mod wake_propagation;
mod wall_clamp;
mod window_gather;

pub use box_walls::BoxWalls;
pub use distance_link::{DistanceLink, DISTANCE_LINK_COMPONENT_ID};
pub use grain_components::GrainComponents;
pub use grain_motion::GrainMotion;
pub use locked_cluster::LockedCluster;
#[cfg(feature = "tick_profile")]
pub use order_free::profile as tick_profile;
pub use penetration::measure_penetration;
pub use penetration_report::PenetrationReport;
pub use region_resolver::RegionResolver;
pub use resolver_config::{Kernel, ResolverConfig};
pub use resolver_error::ResolverError;
pub use resolver_stats::ResolverStats;
pub use rest_state::REST_WOKEN;
pub use sleep_params::SleepParams;
pub use sphere_body::{SphereBody, SPHERE_BODY_COMPONENT_ID};
pub use sphere_params::SphereParams;
