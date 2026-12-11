//! Disc collision resolver built on small per-region buffers.
//!
//! Each tick the resolver reads the current buffer, sorts grains into
//! square blocks of grid cells, groups blocks into regions of about a
//! thousand grains, and solves each region in a buffer small enough to stay
//! in L1: owned grains plus a read-only halo of neighbours from the same
//! snapshot. Regions own disjoint grains, so they run in parallel; results
//! are written once to the next buffer. Nothing depends on thread
//! scheduling, so the result is the same for any thread count.

mod block_grid;
mod counting_sort;
mod disc_kernel;
mod disc_params;
mod disjoint_writer;
mod grain_components;
mod grain_motion;
mod grain_record;
mod grain_snapshot;
mod grain_writeback;
mod penetration;
mod penetration_report;
mod region;
mod region_buffer;
mod region_partition;
mod region_resolver;
mod resolver_config;
mod resolver_error;
mod resolver_stats;

pub use disc_kernel::resolve_grain;
pub use disc_params::DiscParams;
pub use grain_components::GrainComponents;
pub use grain_motion::GrainMotion;
pub use penetration::measure_penetration;
pub use penetration_report::PenetrationReport;
pub use region_resolver::RegionResolver;
pub use resolver_config::ResolverConfig;
pub use resolver_error::ResolverError;
pub use resolver_stats::ResolverStats;
