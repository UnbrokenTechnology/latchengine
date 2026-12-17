use latch_core::define_component; use latch_core::ecs::{ComponentId, SystemDescriptor, SystemHandle, World}; use latch_core::spawn;
pub const UNITS_PER_METER: i32 = 100_000; // 10 micrometers precision
pub const UNITS_PER_NDC: i32 = 10 * UNITS_PER_METER; // 1 NDC = 10 meters

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub x: i32, // Fixed-point: units (10 µm precision)
    pub y: i32,
}
define_component!(Position, 1, "Position");

#[derive(Clone, Copy, Debug)]
pub struct Velocity {
    pub x: i16, // Fixed-point: units per tick (10 µm precision)
    pub y: i16,
}
define_component!(Velocity, 2, "Velocity");

#[derive(Clone, Copy, Debug)]
pub struct Color {
    pub r: u8, // 0-255
    pub g: u8,
    pub b: u8,
}
define_component!(Color, 3, "Color");

// ============================================================================
// Systems
// ============================================================================

#[derive(Clone, Copy)]
struct TilePair {
    len: usize,
    pos_read: *const Position,
    pos_write: *mut Position,
    vel_read: *const Velocity,
    vel_write: *mut Velocity,
}

// SAFETY: Each tile covers a disjoint range of rows, so sharing the raw pointers across
// threads is safe as long as every tile is processed exactly once.
unsafe impl Send for TilePair {}
unsafe impl Sync for TilePair {}

pub struct PhysicsSystem {
    handle: SystemHandle,
    component_filter: Vec<ComponentId>,
    tiles: Vec<TilePair>,
}

impl PhysicsSystem {
    pub fn new(world: &mut World) -> Self {
        let descriptor = SystemDescriptor::new("physics")
            .reads([Position::ID, Velocity::ID])
            .writes([Position::ID, Velocity::ID]);

        let component_filter = descriptor.all_components().to_vec();
        let handle = world
            .register_system(descriptor)
            .expect("failed to register physics system");

        Self {
            handle,
            component_filter,
            tiles: Vec::new(),
        }
    }

    pub fn run(&mut self, world: &mut World, _dt: f32) {
        use rayon::prelude::*;
        use std::slice;

        if cfg!(debug_assertions) {
            debug_assert!(world.system_descriptor(self.handle).is_some());
        }

        world.for_each(&self.component_filter, |storage| {
            let (pos_col, vel_col) = storage
                .columns_mut_pair(Position::ID, Velocity::ID)
                .expect("archetype missing position/velocity columns");

            debug_assert_eq!(pos_col.page_count(), vel_col.page_count());

            self.tiles.clear();
            self.tiles.reserve(pos_col.page_count());

            for page_idx in 0..pos_col.page_count() {
                let range = pos_col.page_range(page_idx);
                if range.is_empty() {
                    continue;
                }

                let start = range.start;
                let end = range.end;

                let (pos_read, pos_write) = pos_col
                    .slice_rw_typed::<Position>(start..end)
                    .expect("position tile slice");
                let (vel_read, vel_write) = vel_col
                    .slice_rw_typed::<Velocity>(start..end)
                    .expect("velocity tile slice");

                debug_assert_eq!(pos_read.len(), vel_read.len());

                self.tiles.push(TilePair {
                    len: pos_read.len(),
                    pos_read: pos_read.as_ptr(),
                    pos_write: pos_write.as_mut_ptr(),
                    vel_read: vel_read.as_ptr(),
                    vel_write: vel_write.as_mut_ptr(),
                });
            }

            self.tiles.par_iter().for_each(|tile| unsafe {
                let pos_in = slice::from_raw_parts(tile.pos_read, tile.len);
                let pos_out = slice::from_raw_parts_mut(tile.pos_write, tile.len);
                let vel_in = slice::from_raw_parts(tile.vel_read, tile.len);
                let vel_out = slice::from_raw_parts_mut(tile.vel_write, tile.len);

                for i in 0..tile.len {
                    let src_pos = pos_in[i];
                    let src_vel = vel_in[i];
                    let dst_pos = &mut pos_out[i];
                    let dst_vel = &mut vel_out[i];

                    let bound = UNITS_PER_NDC;

                    dst_pos.x = src_pos.x + src_vel.x as i32;
                    dst_pos.y = src_pos.y + src_vel.y as i32;

                    if dst_pos.x < -bound {
                        dst_pos.x += ((-bound) - dst_pos.x) * 2;
                        dst_vel.x = src_vel.x.saturating_neg();
                    } else if dst_pos.x > bound {
                        dst_pos.x += (bound - dst_pos.x) * 2;
                        dst_vel.x = src_vel.x.saturating_neg();
                    } else {
                        dst_vel.x = src_vel.x;
                    }

                    if dst_pos.y < -bound {
                        dst_pos.y += ((-bound) - dst_pos.y) * 2;
                        dst_vel.y = src_vel.y.saturating_neg();
                    } else if dst_pos.y > bound {
                        dst_pos.y += (bound - dst_pos.y) * 2;
                        dst_vel.y = src_vel.y.saturating_neg();
                    } else {
                        dst_vel.y = src_vel.y;
                    }
                }
            });
        });
    }
}
