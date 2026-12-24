//! A tick of four small systems in two stages.

use benchmark::benchmark;
use latch_core::define_component;
use latch_core::ecs::EntityBuilder;
use latch_core::scheduler::{Key, Schedule, Simulation, System, TickInputs};

#[derive(Clone, Copy)]
#[repr(C)]
struct Position([i32; 2]);
define_component!(Position, 8_301, "HarnessPosition");

#[derive(Clone, Copy)]
#[repr(C)]
struct Velocity([i32; 2]);
define_component!(Velocity, 8_302, "HarnessVelocity");

#[derive(Clone, Copy)]
#[repr(C)]
struct Thrust([i32; 2]);
define_component!(Thrust, 8_303, "HarnessThrust");

#[derive(Clone, Copy)]
#[repr(C)]
struct Health {
    now: i32,
    max: i32,
}
define_component!(Health, 8_304, "HarnessHealth");

#[derive(Clone, Copy)]
#[repr(C)]
struct Cooldown(i32);
define_component!(Cooldown, 8_305, "HarnessCooldown");
latch_core::define_random_stream!(Regenerate, 1);

fn schedule() -> Schedule {
    Schedule::build(vec![
        System::new("steer")
            .reads::<Thrust>()
            .writes::<Velocity>()
            .each(|c| {
                let (thrust, velocity) = (c.read::<Thrust>()?, c.write::<Velocity>()?);
                for (v, t) in velocity.iter_mut().zip(thrust) {
                    for axis in 0..2 {
                        v.0[axis] += t.0[axis] - v.0[axis] / 16;
                    }
                }
                Ok(())
            }),
        System::new("regenerate")
            .writes::<Health>()
            .rolls::<Regenerate>()
            .each(|c| {
                let (keys, health) = (c.keys()?, c.write::<Health>()?);
                let rolls = c.rolls::<Regenerate>()?;
                for (h, key) in health.iter_mut().zip(keys) {
                    h.now = (h.now + (rolls.of(*key).next_u64() % 5) as i32 - 2).clamp(0, h.max);
                }
                Ok(())
            }),
        System::new("cool down").writes::<Cooldown>().each(|c| {
            for cooldown in c.write::<Cooldown>()?.iter_mut() {
                cooldown.0 = if cooldown.0 <= 0 { 30 } else { cooldown.0 - 1 };
            }
            Ok(())
        }),
        System::new("move")
            .reads::<Velocity>()
            .writes::<Position>()
            .each(|c| {
                let (velocity, position) = (c.read::<Velocity>()?, c.write::<Position>()?);
                for (p, v) in position.iter_mut().zip(velocity) {
                    for axis in 0..2 {
                        p.0[axis] = p.0[axis].wrapping_add(v.0[axis]);
                    }
                }
                Ok(())
            }),
    ])
    .expect("benchmark schedule")
}

fn walkers(count: u64) -> Simulation {
    let mut sim = Simulation::new(schedule(), 7);
    for i in 0..count {
        let walker = EntityBuilder::new()
            .with(Position([i as i32, 0]))
            .with(Velocity([0, 0]))
            .with(Thrust([(i % 5) as i32 - 2, (i % 3) as i32 - 1]))
            .with(Health { now: 50, max: 100 })
            .with(Cooldown((i % 30) as i32));
        sim.spawn(Key(i), walker).unwrap();
    }
    for _ in 0..3 {
        sim.tick(&TickInputs::new()).unwrap();
    }
    sim
}

/// With 100 entities this is the scheduler's own cost.
#[benchmark(setup = walkers, args = [100, 100_000, 1_000_000])]
fn tick(sim: &mut Simulation) {
    sim.tick(&TickInputs::new()).unwrap();
}
