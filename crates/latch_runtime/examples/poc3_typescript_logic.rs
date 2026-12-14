//! PoC 3. Copy a small set of ECS values through QuickJS and write them back.
//! This uses JavaScript directly. No TypeScript compiler is involved.

use latch_core::ecs::{EntityBuilder, World};
use latch_script::runtime::ScriptRuntime;

// ============================================================================
// COMPONENTS
// ============================================================================

#[derive(Debug, Clone, Copy)]
#[repr(C)]
struct Position {
    x: i32,
    y: i32,
}

latch_core::define_component!(Position, 100, "Position");

#[derive(Debug, Clone, Copy)]
#[repr(C)]
struct Velocity {
    x: i32,
    y: i32,
}

latch_core::define_component!(Velocity, 101, "Velocity");

// ============================================================================
// MAIN
// ============================================================================

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("=== PoC 3: JavaScript Game Logic ===\n");

    let mut world = World::new();

    println!("1. Spawning 10 entities with Position + Velocity...");

    for i in 0..10 {
        let x = i * 2000;
        let y = i * 1000;
        let vx = if i % 2 == 0 { 100 } else { -100 };
        let vy = 200;

        world.spawn(
            EntityBuilder::new()
                .with(Position { x, y })
                .with(Velocity { x: vx, y: vy }),
        )?;
    }

    println!("   ✓ Spawned 10 entities\n");

    println!("2. Defining JavaScript game logic...\n");

    // Set up QuickJS runtime
    let runtime = ScriptRuntime::new()?;

    // Inject print() function so JavaScript can log
    runtime.context.with(|ctx| {
        let print_fn = rquickjs::Function::new(ctx.clone(), |msg: String| {
            println!("  [JS] {}", msg);
        })?;
        ctx.globals().set("print", print_fn)?;
        Ok::<_, rquickjs::Error>(())
    })?;

    // This is what developers write - pure game logic!
    let game_logic = r#"
        // Game logic: Update positions based on velocities
        // This is what game developers write!
        
        function updatePositions(positions, velocities, count, dt) {
            print("JavaScript: Updating " + count + " entities");
            print("  dt = " + dt);
            
            // positions: [x0, y0, x1, y1, x2, y2, ...]
            // velocities: [vx0, vy0, vx1, vy1, ...]
            
            for (let i = 0; i < count; i++) {
                const idx = i * 2;
                
                // Read current state
                const x = positions[idx + 0];
                const y = positions[idx + 1];
                const vx = velocities[idx + 0];
                const vy = velocities[idx + 1];
                
                // Game logic: simple physics
                const newX = x + Math.floor(vx * dt);
                const newY = y + Math.floor(vy * dt);
                
                // Write back
                positions[idx + 0] = newX;
                positions[idx + 1] = newY;
                
                // Log first few for verification
                if (i < 3) {
                    print("  [" + i + "] (" + x + ", " + y + ") + (" + vx + ", " + vy + ") * " + dt + " = (" + newX + ", " + newY + ")");
                }
            }
        }
        
        function bounceOffWalls(positions, velocities, count, bounds) {
            print("JavaScript: Checking wall collisions for " + count + " entities");
            
            for (let i = 0; i < count; i++) {
                const idx = i * 2;
                
                const x = positions[idx + 0];
                const y = positions[idx + 1];
                let vx = velocities[idx + 0];
                let vy = velocities[idx + 1];
                
                // Bounce logic
                if (x < -bounds || x > bounds) {
                    vx = -vx;
                    velocities[idx + 0] = vx;
                }
                if (y < -bounds || y > bounds) {
                    vy = -vy;
                    velocities[idx + 1] = vy;
                }
            }
        }
    "#;

    runtime.execute(game_logic)?;
    println!("   ✓ JavaScript systems loaded\n");

    println!("3. Running simulation with JavaScript logic...\n");

    // Run for 3 ticks
    for tick in 0..3 {
        println!("--- Tick {} ---", tick);

        let (total_entities, modified_positions, modified_velocities) =
            runtime.context.with(|ctx| {
                // Use proper archetype iteration (like poc2)
                let position_archs = world.archetypes_with(Position::ID);
                let velocity_archs = world.archetypes_with(Velocity::ID);

                // Find intersection
                let mut total_entities = 0;
                let mut all_positions: Vec<i32> = Vec::new();
                let mut all_velocities: Vec<i32> = Vec::new();

                for &arch_id in position_archs {
                    // Check if this archetype also has Velocity
                    if !velocity_archs.contains(&arch_id) {
                        continue;
                    }

                    // Get component columns
                    if let (Some(positions), Some(velocities)) = (
                        world.column::<Position>(arch_id),
                        world.column::<Velocity>(arch_id),
                    ) {
                        let count = positions.len();
                        total_entities += count;

                        // Pack into flat arrays for JavaScript
                        for i in 0..count {
                            all_positions.push(positions[i].x);
                            all_positions.push(positions[i].y);
                            all_velocities.push(velocities[i].x);
                            all_velocities.push(velocities[i].y);
                        }
                    }
                }

                if total_entities == 0 {
                    println!("  No entities found!");
                    return Ok((0, Vec::new(), Vec::new()));
                }

                println!("  Found {} entities across archetypes", total_entities);

                // Convert to JavaScript arrays by building a string and eval'ing it
                let pos_str = format!(
                    "[{}]",
                    all_positions
                        .iter()
                        .map(|x| x.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                );
                let vel_str = format!(
                    "[{}]",
                    all_velocities
                        .iter()
                        .map(|x| x.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                );

                let pos_array = ctx.eval::<rquickjs::Array, _>(pos_str.as_str())?;
                let vel_array = ctx.eval::<rquickjs::Array, _>(vel_str.as_str())?;

                // Call JavaScript updatePositions
                let update_fn: rquickjs::Function = ctx.globals().get("updatePositions")?;
                let dt = latch_core::time::TICK_DURATION.as_secs_f64();

                let result = update_fn.call::<_, ()>((
                    pos_array.clone(),
                    vel_array.clone(),
                    total_entities,
                    dt,
                ));

                if let Err(e) = result {
                    eprintln!("  ERROR calling updatePositions: {:?}", e);
                    return Err(e);
                }

                // Get modified arrays back
                let modified_positions: Vec<i32> = (0..all_positions.len())
                    .map(|i| pos_array.get::<i32>(i).unwrap_or(0))
                    .collect();

                all_positions = modified_positions;

                // Call JavaScript bounceOffWalls
                let bounce_fn: rquickjs::Function = ctx.globals().get("bounceOffWalls")?;
                let bounds = 10000; // Bounce at ±10000 units

                bounce_fn.call::<_, ()>((pos_array, vel_array.clone(), total_entities, bounds))?;

                // Get modified velocities back
                let modified_velocities: Vec<i32> = (0..all_velocities.len())
                    .map(|i| vel_array.get::<i32>(i).unwrap_or(0))
                    .collect();

                all_velocities = modified_velocities;

                println!("  ✓ JavaScript logic executed\n");

                // Return the modified arrays so we can write them back
                Ok::<_, rquickjs::Error>((total_entities, all_positions, all_velocities))
            })?;

        // Write modified data back to ECS in the next buffer
        // Get archetype IDs before taking mutable borrow
        let position_archs: Vec<_> = world.archetypes_with(Position::ID).to_vec();
        let velocity_archs: Vec<_> = world.archetypes_with(Velocity::ID).to_vec();

        let mut entity_idx = 0;
        for arch_id in position_archs {
            if !velocity_archs.contains(&arch_id) {
                continue;
            }

            if let Some(storage) = world.storage_mut(arch_id) {
                let (pos, vel) = storage.columns_mut_pair(Position::ID, Velocity::ID)?;
                let positions = pos.column_slice_write::<Position>()?;
                let velocities = vel.column_slice_write::<Velocity>()?;

                for i in 0..positions.len() {
                    let data_idx = entity_idx * 2;
                    positions[i].x = modified_positions[data_idx + 0];
                    positions[i].y = modified_positions[data_idx + 1];
                    velocities[i].x = modified_velocities[data_idx + 0];
                    velocities[i].y = modified_velocities[data_idx + 1];
                    entity_idx += 1;
                }
            }
        }

        assert_eq!(entity_idx, 10);
        println!("  ✓ Wrote {} entity updates back to ECS", total_entities);

        // CRITICAL: Swap buffers so next tick reads what we just wrote!
        world.swap_buffers();

        println!();
    }

    println!("4. Verifying final state...\n");

    let position_archs = world.archetypes_with(Position::ID);
    let velocity_archs = world.archetypes_with(Velocity::ID);

    let mut entity_count = 0;
    for &arch_id in position_archs {
        if !velocity_archs.contains(&arch_id) {
            continue;
        }

        if let (Some(positions), Some(velocities)) = (
            world.column::<Position>(arch_id),
            world.column::<Velocity>(arch_id),
        ) {
            for i in 0..positions.len().min(5) {
                println!(
                    "   Entity {}: pos=({}, {}), vel=({}, {})",
                    entity_count, positions[i].x, positions[i].y, velocities[i].x, velocities[i].y
                );
                entity_count += 1;
            }
        }
    }

    println!("\n=== PoC 3 Complete! ===\n");
    let first = world.column::<Position>(position_archs[0]).unwrap()[0];
    assert_eq!((first.x, first.y), (3, 9));
    Ok(())
}
