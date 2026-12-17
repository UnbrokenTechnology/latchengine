use latch_core::define_component; use latch_core::ecs::{ComponentId, EntityId, RelationBuffer, RelationType, SystemDescriptor, SystemHandle, World}; use latch_core::spawn;
pub const UNITS_PER_METER: i32 = 100_000;
pub const UNITS_PER_NDC: i32 = 2 * UNITS_PER_METER;
pub const PARTICLE_RADIUS: i32 = 1000; // 5 mm radius particles
pub const PARTICLE_DIAMETER: i32 = PARTICLE_RADIUS * 2;
pub const FLOOR_Y: i32 = -UNITS_PER_NDC / 2; // keep pile within view
pub const DEBUG_ENTITY_ID: Option<EntityId> = None;
pub const DEBUG_NEIGHBOR_LIMIT: usize = 8;
pub const COLLISION_RELATION: RelationType = RelationType::new(1);
pub const AXIS_JITTER_EPSILON: f32 = 0.000_1;
pub const AXIS_JITTER_PUSH: f32 = 1.0;
pub const COLLISION_LINEAR_DAMPING: f32 = 0.96;
pub const COLLISION_TANGENT_FRICTION: f32 = 0.2;

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}
define_component!(Position, 1, "Position");

#[derive(Clone, Copy, Debug)]
pub struct Velocity {
    pub x: i16,
    pub y: i16,
}
define_component!(Velocity, 2, "Velocity");

#[derive(Clone, Copy, Debug)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}
define_component!(Color, 3, "Color");

// ============================================================================
// Systems
// ============================================================================

pub struct MovementSystem {
    #[allow(dead_code)]
    handle: SystemHandle,
    component_filter: Vec<ComponentId>,
}

impl MovementSystem {
    pub fn new(world: &mut World) -> Self {
        let descriptor = SystemDescriptor::new("movement")
            .reads([Position::ID, Velocity::ID])
            .writes([Position::ID, Velocity::ID]);

        let component_filter = descriptor.all_components().to_vec();
        let handle = world
            .register_system(descriptor)
            .expect("failed to register movement system");

        Self {
            handle,
            component_filter,
        }
    }

    pub fn run(&mut self, world: &mut World) {
        const GRAVITY: i16 = -50; // Downward acceleration

        world.for_each(&self.component_filter, |storage| {
            let page_count = {
                let column = storage
                    .column(Position::ID)
                    .expect("position column missing");
                column.page_count()
            };
            for page_idx in 0..page_count {
                let range = {
                    let column = storage
                        .column(Position::ID)
                        .expect("position column missing");
                    column.page_range(page_idx)
                };
                if range.is_empty() {
                    continue;
                }

                let (pos_col, vel_col) = storage
                    .columns_mut_pair(Position::ID, Velocity::ID)
                    .expect("archetype missing position/velocity columns");

                let (pos_read, pos_write) = pos_col
                    .slice_rw_typed::<Position>(range.clone())
                    .expect("position tile slice");
                let (vel_read, vel_write) = vel_col
                    .slice_rw_typed::<Velocity>(range.clone())
                    .expect("velocity tile slice");

                for i in 0..pos_read.len() {
                    let src_pos = pos_read[i];
                    let src_vel = vel_read[i];

                    let mut pos_x = src_pos.x as f32;
                    let mut pos_y = src_pos.y as f32;
                    let mut vel_x = src_vel.x as f32;
                    let mut vel_y_f = src_vel.y as f32;

                    vel_y_f = (vel_y_f + GRAVITY as f32).max(-10_000.0);
                    vel_y_f = vel_y_f.clamp(
                        -(PARTICLE_DIAMETER - 1) as f32,
                        (PARTICLE_DIAMETER - 1) as f32,
                    );

                    pos_x += vel_x;
                    pos_y += vel_y_f;

                    let horizontal_bound = (UNITS_PER_NDC - PARTICLE_RADIUS) as f32;
                    let floor = (FLOOR_Y + PARTICLE_RADIUS) as f32;

                    if pos_x < -horizontal_bound {
                        pos_x = -horizontal_bound;
                        vel_x = 0.0;
                    } else if pos_x > horizontal_bound {
                        pos_x = horizontal_bound;
                        vel_x = 0.0;
                    }

                    if pos_y < floor {
                        let penetration = floor - pos_y;
                        pos_y = floor;
                        if penetration > 0.0 && vel_y_f < 0.0 {
                            vel_y_f = 0.0;
                        }
                    }

                    let new_x = pos_x.round() as i32;
                    let new_y = pos_y.round() as i32;
                    let new_vel_x = vel_x.round() as i32;
                    let new_vel_y = vel_y_f.round() as i32;

                    pos_write[i] = Position { x: new_x, y: new_y };
                    vel_write[i] = Velocity {
                        x: new_vel_x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                        y: new_vel_y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    };
                }
            }
        });
    }
}

pub struct CollisionSystem {
    #[allow(dead_code)]
    handle: SystemHandle,
    component_filter: Vec<ComponentId>,
    iterations: usize,
}

impl CollisionSystem {
    pub fn new(world: &mut World, iterations: usize) -> Self {
        let descriptor = SystemDescriptor::new("collision")
            .reads([Position::ID, Velocity::ID])
            .writes([Position::ID, Velocity::ID]);

        let component_filter = descriptor.all_components().to_vec();
        let handle = world
            .register_system(descriptor)
            .expect("failed to register collision system");

        Self {
            handle,
            component_filter,
            iterations: iterations.max(1),
        }
    }

    pub fn run(&mut self, world: &mut World, relations: &RelationBuffer) {
        world.for_each(&self.component_filter, |storage| {
            let archetype_id = storage.plan().layout.id();
            let entity_count = storage.entity_count();
            if entity_count == 0 {
                return;
            }

            let entity_ids: Vec<EntityId> = storage
                .entity_ids_slice(0..entity_count)
                .expect("entity id slice")
                .to_vec();

            let (pos_col, vel_col) = storage
                .columns_mut_pair(Position::ID, Velocity::ID)
                .expect("archetype missing position/velocity columns");
            let pos_write = pos_col
                .column_slice_write::<Position>()
                .expect("position column slice");
            let vel_write = vel_col
                .column_slice_write::<Velocity>()
                .expect("velocity column slice");

            for _ in 0..self.iterations {
                for row_index in 0..entity_count {
                    let entity_id = entity_ids[row_index];
                    let jitter_sign = if entity_id % 2 == 0 { -1.0 } else { 1.0 };
                    let debug_this_entity = DEBUG_ENTITY_ID
                        .map(|target| target == entity_id)
                        .unwrap_or(false);
                    let neighbors = relations.relations_for_entity_id(entity_id);

                    let base_pos_x = pos_write[row_index].x as f32;
                    let base_pos_y = pos_write[row_index].y as f32;
                    let mut pos_x = base_pos_x;
                    let mut pos_y = base_pos_y;
                    let mut vel_x = vel_write[row_index].x as f32;
                    let mut vel_y_f = vel_write[row_index].y as f32;

                    if debug_this_entity {
                        println!(
                            "[dbg] collision iter entity={} pos=({}, {}), vel=({}, {}) neighbors={}",
                            entity_id,
                            pos_write[row_index].x,
                            pos_write[row_index].y,
                            vel_write[row_index].x,
                            vel_write[row_index].y,
                            neighbors.len()
                        );
                    }

                    for (idx, relation) in neighbors.iter().enumerate() {
                        let (neighbor_x, neighbor_y) = if let Some(loc) = relation.other_location {
                            if loc.archetype == archetype_id && loc.row < pos_write.len() {
                                let neighbor = pos_write[loc.row];
                                (neighbor.x as f32, neighbor.y as f32)
                            } else if let Some(delta) = relation.delta {
                                (
                                    base_pos_x + delta.dx as f32,
                                    base_pos_y + delta.dy as f32,
                                )
                            } else {
                                continue;
                            }
                        } else if let Some(delta) = relation.delta {
                            (
                                base_pos_x + delta.dx as f32,
                                base_pos_y + delta.dy as f32,
                            )
                        } else {
                            continue;
                        };

                        let dx = pos_x - neighbor_x;
                        let dy = pos_y - neighbor_y;
                        let dist_sq = dx.mul_add(dx, dy * dy);
                        if dist_sq <= 1.0 {
                            continue;
                        }
                        let dist = dist_sq.sqrt();
                        let penetration = (PARTICLE_DIAMETER as f32) - dist;
                        if penetration <= 0.0 {
                            continue;
                        }

                        let normal_x = dx / dist;
                        let normal_y = dy / dist;
                        let correction = penetration * 0.5;
                        pos_x += normal_x * correction;
                        pos_y += normal_y * correction;

                        if normal_x.abs() <= AXIS_JITTER_EPSILON {
                            pos_x += jitter_sign * AXIS_JITTER_PUSH;
                        } else if normal_y.abs() <= AXIS_JITTER_EPSILON {
                            pos_y += jitter_sign * AXIS_JITTER_PUSH;
                        }

                        let rel_vel = vel_x * normal_x + vel_y_f * normal_y;
                        if rel_vel < 0.0 {
                            vel_x -= normal_x * rel_vel;
                            vel_y_f -= normal_y * rel_vel;
                        }

                        let tangent_x = -normal_y;
                        let tangent_y = normal_x;
                        let rel_tangent = vel_x * tangent_x + vel_y_f * tangent_y;
                        if rel_tangent.abs() > f32::EPSILON {
                            let friction_impulse = rel_tangent * COLLISION_TANGENT_FRICTION;
                            vel_x -= tangent_x * friction_impulse;
                            vel_y_f -= tangent_y * friction_impulse;
                        }

                        if debug_this_entity && idx < DEBUG_NEIGHBOR_LIMIT {
                            let (dx_dbg, dy_dbg) = relation
                                .delta
                                .map(|d| (d.dx, d.dy))
                                .unwrap_or((0, 0));
                            println!(
                                "  -> neighbor={} delta=({}, {}), pen={:.2}, normal=({:.2}, {:.2})",
                                relation.other.index(),
                                dx_dbg,
                                dy_dbg,
                                penetration,
                                normal_x,
                                normal_y
                            );
                        }
                    }

                    let horizontal_bound = (UNITS_PER_NDC - PARTICLE_RADIUS) as f32;
                    let floor = (FLOOR_Y + PARTICLE_RADIUS) as f32;

                    if pos_x < -horizontal_bound {
                        pos_x = -horizontal_bound;
                        vel_x = 0.0;
                    } else if pos_x > horizontal_bound {
                        pos_x = horizontal_bound;
                        vel_x = 0.0;
                    }

                    if pos_y < floor {
                        let penetration = floor - pos_y;
                        pos_y = floor;
                        if penetration > 0.0 && vel_y_f < 0.0 {
                            vel_y_f = 0.0;
                        }
                    }

                    vel_x *= COLLISION_LINEAR_DAMPING;
                    vel_y_f *= COLLISION_LINEAR_DAMPING;

                    pos_write[row_index] = Position {
                        x: pos_x.round() as i32,
                        y: pos_y.round() as i32,
                    };
                    vel_write[row_index] = Velocity {
                        x: vel_x
                            .round()
                            .clamp(i16::MIN as f32, i16::MAX as f32) as i16,
                        y: vel_y_f
                            .round()
                            .clamp(i16::MIN as f32, i16::MAX as f32) as i16,
                    };
                }
            }
        });
    }
}
