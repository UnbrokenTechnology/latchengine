//! Query views: indices over components, built once per tick and read by any
//! system that declares them (`docs/query_accelerator_design.md`).
//!
//! * [`SpatialGrid`]: what is near, for entities of similar size (default).
//! * [`Bvh`]: what a ray hits, and what is near when sizes differ much.
//! * [`InvertedIndex`]: the entities with a value, such as a faction.
//!
//! How far a query looks is a [`Distance`] of a [`LookRange`], within the
//! [`WorldLimits`] of the game.
//!
//! [`QueryRegistry`] and the relation accelerators are the older interface,
//! outside the scheduler.

mod accelerator;
mod attribute;
mod bounds;
mod bvh;
mod cuboid;
mod distance;
mod extent;
mod inverted_index;
mod leaf;
mod located;
mod look_range;
mod near;
mod query_view;
mod query_views;
mod radix_sort;
mod ray;
mod ray_hit;
mod relation;
mod round;
mod rows;
mod spatial_grid;
mod spatial_hash;
mod tree;
mod view_source;
mod world_limits;

pub use accelerator::RelationAccelerator;
pub use attribute::Attribute;
pub use bvh::Bvh;
pub use distance::Distance;
pub use extent::Extent;
pub use inverted_index::InvertedIndex;
pub use located::Located;
pub use look_range::LookRange;
pub use near::Near;
pub use query_view::QueryView;
pub(crate) use query_views::ViewId;
pub use query_views::QueryViews;
pub use ray::Ray;
pub use ray_hit::RayHit;
pub use relation::{
    EntityRelationEntry, RelationBuffer, RelationDelta, RelationIter, RelationLocation,
    RelationPayloadRange, RelationRecord, RelationType,
};
pub use rows::Rows;
pub use spatial_grid::SpatialGrid;
pub use spatial_hash::{
    reset_spatial_hash_metrics, spatial_hash_metrics_snapshot, SpatialHashConfig, SpatialHashGrid,
    SpatialHashMetricsSnapshot,
};
pub use view_source::ViewSource;
pub(crate) use world_limits::in_meters;
pub use world_limits::{Limits, StandardLimits, WorldLimits};

use crate::ecs::World;
use std::collections::HashMap;

/// Owns all registered relation accelerators and coordinates rebuild/emit passes.
pub struct QueryRegistry {
    accelerators: Vec<Box<dyn RelationAccelerator + Send + Sync>>,
    by_type: HashMap<u16, usize>,
}

impl QueryRegistry {
    pub fn new() -> Self {
        Self {
            accelerators: Vec::new(),
            by_type: HashMap::new(),
        }
    }

    pub fn register(&mut self, accelerator: Box<dyn RelationAccelerator + Send + Sync>) {
        let ty = accelerator.relation_type().raw();
        if self.by_type.contains_key(&ty) {
            panic!("relation accelerator for type {} already registered", ty);
        }
        self.accelerators.push(accelerator);
        self.by_type.insert(ty, self.accelerators.len() - 1);
    }

    pub fn rebuild_all(&mut self, world: &World, buffer: &mut RelationBuffer) {
        for accelerator in &mut self.accelerators {
            accelerator.rebuild(world, buffer);
        }
    }

    pub fn get(&self, relation: RelationType) -> Option<&dyn RelationAccelerator> {
        self.by_type
            .get(&relation.raw())
            .and_then(|&idx| self.accelerators.get(idx))
            .map(|boxed| &**boxed as &dyn RelationAccelerator)
    }
}

impl Default for QueryRegistry {
    fn default() -> Self {
        Self::new()
    }
}
