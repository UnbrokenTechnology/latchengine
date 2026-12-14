//! PoC 3. Copy ECS data into a guest memory and run a hand-written WAT loop.
//! The guest updates its memory in place. The host still copies on both sides.

use bytemuck::{Pod, Zeroable};
use latch_core::ecs::{EntityBuilder, World};
use wasmi::*;

// ============================================================================
// COMPONENTS
// ============================================================================

#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Position {
    x: i32,
    y: i32,
}

latch_core::define_component!(Position, 100, "Position");

#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Velocity {
    x: i32,
    y: i32,
}

latch_core::define_component!(Velocity, 101, "Velocity");

// ============================================================================
// WASM MODULE (in production, compiled from TypeScript)
// ============================================================================

const WASM_MODULE: &str = r#"
(module
  ;; Import memory from host
  (import "env" "memory" (memory 1))
  
  ;; updatePositions(pos_offset, vel_offset, count, dt)
  (func $updatePositions (export "updatePositions")
    (param $pos_offset i32)
    (param $vel_offset i32) 
    (param $count i32)
    (param $dt f32)
    
    (local $i i32)
    (local $idx i32)
    (local $x i32)
    (local $y i32)
    (local $vx i32)
    (local $vy i32)
    
    (loop $continue
      ;; Calculate index: i * 8 (2 i32s * 4 bytes)
      (local.set $idx (i32.mul (local.get $i) (i32.const 8)))
      
      ;; Load position (x, y)
      (local.set $x (i32.load (i32.add (local.get $pos_offset) (local.get $idx))))
      (local.set $y (i32.load (i32.add (local.get $pos_offset) (i32.add (local.get $idx) (i32.const 4)))))
      
      ;; Load velocity (vx, vy)
      (local.set $vx (i32.load (i32.add (local.get $vel_offset) (local.get $idx))))
      (local.set $vy (i32.load (i32.add (local.get $vel_offset) (i32.add (local.get $idx) (i32.const 4)))))
      
      ;; Update: x += vx * dt, y += vy * dt
      ;; Convert i32 to f32, multiply by dt, truncate back to i32
      (local.set $x (i32.add (local.get $x) 
        (i32.trunc_f32_s (f32.mul (f32.convert_i32_s (local.get $vx)) (local.get $dt)))))
      (local.set $y (i32.add (local.get $y) 
        (i32.trunc_f32_s (f32.mul (f32.convert_i32_s (local.get $vy)) (local.get $dt)))))
      
      ;; Store back
      (i32.store (i32.add (local.get $pos_offset) (local.get $idx)) (local.get $x))
      (i32.store (i32.add (local.get $pos_offset) (i32.add (local.get $idx) (i32.const 4))) (local.get $y))

      ;; i++
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      
      ;; Loop if i < count
      (br_if $continue (i32.lt_u (local.get $i) (local.get $count)))
    )
  )
)
"#;

// ============================================================================
// MAIN
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut world = World::new();

    println!("1. Spawning 1000 entities...");

    for i in 0..1000 {
        let x = i * 10;
        let y = i * 20;
        let vx = if i % 2 == 0 { 100 } else { -100 };

        world.spawn(
            EntityBuilder::new()
                .with(Position { x, y })
                .with(Velocity { x: vx, y: 100 }),
        )?;
    }
    println!("   ✓ Spawned 1000 entities\n");

    println!("2. Setting up WASM runtime with shared memory...");

    // Create WASM engine and store
    let engine = Engine::default();
    let mut store = Store::new(&engine, ());

    // Create shared memory
    let memory = Memory::new(&mut store, MemoryType::new(1, None))?;

    // Parse WASM module
    let module = Module::new(&engine, WASM_MODULE.as_bytes())?;

    // Link the shared memory
    let mut linker = <Linker<()>>::new(&engine);
    linker.define("env", "memory", memory)?;

    // Instantiate
    let instance = linker.instantiate_and_start(&mut store, &module)?;

    println!("   ✓ WASM module loaded with shared memory\n");

    let mut positions = Vec::new();
    let mut velocities = Vec::new();
    for &arch in world.archetypes_with(Position::ID) {
        let storage = world.storage(arch).unwrap();
        if !world.archetypes_with(Velocity::ID).contains(&arch) {
            continue;
        }
        for page in storage
            .column(Position::ID)?
            .pages_read_typed::<Position>()?
            .pages()
        {
            positions.extend_from_slice(page);
        }
        for page in storage
            .column(Velocity::ID)?
            .pages_read_typed::<Velocity>()?
            .pages()
        {
            velocities.extend_from_slice(page);
        }
    }
    let count = positions.len();
    assert_eq!(count, 1000);
    assert_eq!(count, velocities.len());

    // Write to shared memory
    let pos_offset = 0;
    let vel_offset = count * std::mem::size_of::<Position>();

    memory.write(&mut store, pos_offset, bytemuck::cast_slice(&positions))?;
    memory.write(&mut store, vel_offset, bytemuck::cast_slice(&velocities))?;

    println!(
        "   Wrote {} positions and velocities to shared memory",
        count
    );
    println!(
        "   Position offset: {}, Velocity offset: {}",
        pos_offset, vel_offset
    );

    // Call WASM function
    let update_fn =
        instance.get_typed_func::<(i32, i32, i32, f32), ()>(&store, "updatePositions")?;

    let dt = latch_core::time::TICK_DURATION_SECS;
    update_fn.call(
        &mut store,
        (pos_offset as i32, vel_offset as i32, count as i32, dt),
    )?;

    memory.read(&store, pos_offset, bytemuck::cast_slice_mut(&mut positions))?;
    for (i, pos) in positions.iter().enumerate() {
        let dx = if i % 2 == 0 { 1 } else { -1 };
        assert_eq!((pos.x, pos.y), (i as i32 * 10 + dx, i as i32 * 20 + 1));
    }
    println!("Verified {count} updated positions in guest memory.");
    Ok(())
}
