use latch_core::{
    collision::{
        BoxWalls, GrainComponents, GrainMotion, RegionResolver, ResolverConfig, SleepParams,
        SphereParams,
    },
    ecs::EntityBuilder,
    game::Axis,
    scheduler::{Schedule, Simulation, System, TickInputs},
    Key, Position, Velocity,
};
struct Ball;
impl GrainComponents for Ball {
    type Position = Position;
    type Velocity = Velocity;
    fn load(p: Position, v: Velocity) -> GrainMotion {
        GrainMotion {
            pos: [p.x, p.y, p.z],
            vel: [v.x as i16, v.y as i16, v.z as i16],
            rest: 0,
            frac: [0; 3],
            record: Default::default(),
        }
    }
    fn store(m: GrainMotion) -> (Position, Velocity) {
        let [x, y, z] = m.pos;
        let [vx, vy, vz] = m.vel.map(i32::from);
        (Position { x, y, z }, Velocity::new(vx, vy, vz))
    }
}
#[test]
fn contact_and_gravity_cannot_push_a_locked_body_out_of_plane() {
    let mut resolver = RegionResolver::new(
        SphereParams {
            diameter: 2000,
            walls: BoxWalls {
                min: [-10000, 0, -10000],
                max: [10000; 3],
            },
            gravity: [0, -50, 80],
            contact_margin: 500,
            linear_damping: latch_core::Fraction::new(0.9),
            tangent_friction: latch_core::Fraction::new(0.2),
            sleep: SleepParams::for_diameter(2000),
        },
        ResolverConfig::default(),
    );
    let system = System::new("contacts")
        .writes::<Position>()
        .writes::<Velocity>()
        .run_world(move |world, _| {
            resolver.run::<Ball>(world).unwrap();
            Ok(())
        });
    let mut sim = Simulation::new(Schedule::build(vec![system]).unwrap(), 0);
    sim.lock_axis(Axis::Z);
    for (k, x) in [(Key(1), -800), (Key(2), 800)] {
        sim.spawn(
            k,
            EntityBuilder::new()
                .with(Position { x, y: 300, z: 700 })
                .with(Velocity::new(0, 0, 90)),
        )
        .unwrap();
        assert_eq!(sim.get::<Position>(k).unwrap().z, 0);
    }
    let start = sim.save();
    let mut inputs = TickInputs::new();
    inputs.set(Key(1), Velocity::new(0, 0, 300));
    for _ in 0..20 {
        sim.tick(&inputs).unwrap();
        for k in [Key(1), Key(2)] {
            assert_eq!(sim.get::<Position>(k).unwrap().z, 0);
            assert_eq!(sim.get::<Velocity>(k).unwrap().z, 0);
        }
    }
    assert!(sim.get::<Position>(Key(1)).unwrap().x < -800);
    sim.restore(&start).unwrap();
    sim.tick(&inputs).unwrap();
    assert_eq!(sim.get::<Position>(Key(1)).unwrap().z, 0);
}

#[test]
fn all_three_planes_project_initial_state_inputs_and_restore() {
    for (index, axis) in [Axis::X, Axis::Y, Axis::Z].into_iter().enumerate() {
        let mut sim = Simulation::new(
            Schedule::build(vec![latch_core::game::movement()]).unwrap(),
            0,
        );
        let k = Key(7);
        sim.spawn(
            k,
            EntityBuilder::new()
                .with(Position {
                    x: 10,
                    y: 10,
                    z: 10,
                })
                .with(Velocity::new(5, 5, 5)),
        )
        .unwrap();
        let before = sim.save();
        sim.lock_axis(axis);
        let mut input = TickInputs::new();
        input.set(k, Velocity::new(5, 5, 5));
        for restore in [false, true] {
            if restore {
                sim.restore(&before).unwrap();
            }
            sim.tick(&input).unwrap();
            let p = sim.get::<Position>(k).unwrap();
            let v = sim.get::<Velocity>(k).unwrap();
            let mut expected = [15; 3];
            expected[index] = 0;
            assert_eq!([p.x, p.y, p.z], expected);
            assert_eq!([v.x, v.y, v.z], expected.map(|value| value / 3));
        }
    }
}
