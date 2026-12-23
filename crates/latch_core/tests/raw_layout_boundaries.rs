//! Issue #75: component bytes from scripts, the network and saves are
//! checked against the registered layout, and refused with a typed error
//! before any state changes.

use latch_core::{
    define_component,
    ecs::{
        layout_hash, raw_codec, try_register_external_component, Component, ComponentMeta,
        EntityBuilder, EntityBuilderError, FieldMeta, LayoutError, WorldError,
    },
    scheduler::{EntityRecord, Key, Schedule, SimError, Simulation, Snapshot, TickInputs},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Hp(u32);
define_component!(Hp { 0 }, "test.raw.hp");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Pos {
    x: i32,
    y: i32,
}
define_component!(Pos { x, y }, "test.raw.pos");

fn sim() -> Simulation {
    let mut sim = Simulation::new(Schedule::build(vec![]).unwrap(), 7);
    for (k, hp) in [(1, 10), (2, 20), (3, 30)] {
        sim.spawn(
            Key(k),
            EntityBuilder::new()
                .with(Hp(hp))
                .with(Pos { x: k as i32, y: -1 }),
        )
        .unwrap();
    }
    sim.spawn(Key(9), EntityBuilder::new().with(Hp(90)))
        .unwrap();
    sim
}

/// A component with a gap between its declared fields.
fn padded() -> u32 {
    try_register_external_component(
        "test.raw.padded",
        8,
        4,
        8,
        vec![FieldMeta::new("a", 0, 2), FieldMeta::new("b", 4, 4)],
        true,
    )
    .unwrap()
    .id
}

fn not_pod() -> u32 {
    try_register_external_component(
        "test.raw.owner",
        8,
        8,
        8,
        vec![FieldMeta::new("ptr", 0, 8)],
        false,
    )
    .unwrap()
    .id
}

// --- tick inputs (scripts, network) ---------------------------------------

#[test]
fn raw_inputs_round_trip() {
    let mut sim = sim();
    let mut inputs = TickInputs::new();
    inputs
        .set_raw(Key(2), Hp::id(), &77u32.to_ne_bytes())
        .unwrap();
    sim.tick(&inputs).unwrap();
    assert_eq!(sim.get::<Hp>(Key(2)), Some(Hp(77)));
}

#[test]
fn raw_inputs_are_refused_before_they_are_stored() {
    let mut inputs = TickInputs::new();
    assert_eq!(
        inputs.set_raw(Key(1), Hp::id(), &[1, 2, 3]),
        Err(LayoutError::WrongSize {
            component: Hp::id(),
            expected: 4,
            got: 3
        })
    );
    assert!(matches!(
        inputs.set_raw(Key(1), Hp::id(), &[0; 8]),
        Err(LayoutError::WrongSize { got: 8, .. })
    ));
    assert_eq!(
        inputs.set_raw(Key(1), 0xdead_beef, &[0; 4]),
        Err(LayoutError::UnknownComponent {
            component: 0xdead_beef
        })
    );
    assert!(matches!(
        inputs.set_raw(Key(1), padded(), &[0; 8]),
        Err(LayoutError::HasPadding { padding: 2, .. })
    ));
    assert!(matches!(
        inputs.set_raw(Key(1), not_pod(), &[0; 8]),
        Err(LayoutError::NotPlainData { .. })
    ));
    assert!(inputs.is_empty(), "a refused input must not be kept");
}

#[test]
fn stride_beyond_size_is_padding() {
    let id = try_register_external_component("test.raw.tail", 4, 4, 8, vec![], true)
        .unwrap()
        .id;
    assert!(matches!(
        raw_codec(id),
        Err(LayoutError::HasPadding {
            size: 4,
            stride: 8,
            padding: 4,
            ..
        })
    ));
}

// --- builder raw bytes ----------------------------------------------------

#[test]
fn builder_raw_bytes_are_checked() {
    let ok = EntityBuilder::new()
        .with_raw_bytes(Hp::id(), 5u32.to_ne_bytes().to_vec())
        .unwrap();
    let mut sim = Simulation::new(Schedule::build(vec![]).unwrap(), 0);
    sim.spawn(Key(4), ok).unwrap();
    assert_eq!(sim.get::<Hp>(Key(4)), Some(Hp(5)));

    assert!(matches!(
        EntityBuilder::new().with_raw_bytes(Hp::id(), vec![0; 5]),
        Err(EntityBuilderError::StrideMismatch {
            expected: 4,
            actual: 5,
            ..
        })
    ));
    assert!(matches!(
        EntityBuilder::new().with_raw_bytes(42, vec![0; 4]),
        Err(EntityBuilderError::ComponentNotRegistered { component_id: 42 })
    ));
    assert!(matches!(
        EntityBuilder::new().with_raw_bytes(padded(), vec![0; 8]),
        Err(EntityBuilderError::Layout(LayoutError::HasPadding { .. }))
    ));
    assert!(matches!(
        EntityBuilder::new().with_raw_bytes(not_pod(), vec![0; 8]),
        Err(EntityBuilderError::Layout(LayoutError::NotPlainData { .. }))
    ));
}

// --- hand-overs and border copies -----------------------------------------

#[test]
fn records_round_trip_between_servers() {
    let mut a = sim();
    let mut b = Simulation::new(Schedule::build(vec![]).unwrap(), 7);
    let record = a.take(Key(2)).unwrap();
    b.insert(&record).unwrap();
    assert_eq!(b.get::<Hp>(Key(2)), Some(Hp(20)));
    assert_eq!(b.get::<Pos>(Key(2)), Some(Pos { x: 2, y: -1 }));
    b.set_ghosts(&[a.record(Key(1)).unwrap()]).unwrap();
    assert_eq!(b.ghost_count(), 1);
}

#[test]
fn bad_records_leave_the_simulation_unchanged() {
    let mut b = sim();
    let before = (
        b.entity_count(),
        b.world().archetypes().count(),
        b.state_hash(),
    );
    let good = b.record(Key(1)).unwrap();
    let with = |components: Vec<(u32, Vec<u8>)>| EntityRecord {
        key: Key(50),
        components,
    };
    let truncated = with(vec![(Hp::id(), vec![1, 2])]);
    let unknown = with(vec![(0x1234_5678, vec![0; 4])]);
    let padding = with(vec![(padded(), vec![0; 8])]);
    let twice = with(vec![(Hp::id(), vec![0; 4]), (Hp::id(), vec![0; 4])]);
    // The right size of another component under this id.
    let wrong_component = with(vec![(Hp::id(), vec![0; 8])]);

    assert!(matches!(
        b.insert(&truncated),
        Err(SimError::World(WorldError::Layout(
            LayoutError::WrongSize { got: 2, .. }
        )))
    ));
    assert!(matches!(
        b.insert(&unknown),
        Err(SimError::World(WorldError::Layout(
            LayoutError::UnknownComponent { .. }
        )))
    ));
    assert!(matches!(
        b.insert(&padding),
        Err(SimError::World(WorldError::Layout(
            LayoutError::HasPadding { .. }
        )))
    ));
    assert!(b.insert(&twice).is_err());
    assert!(matches!(
        b.insert(&wrong_component),
        Err(SimError::World(WorldError::Layout(
            LayoutError::WrongSize { got: 8, .. }
        )))
    ));
    assert!(b.set_ghosts(&[good.clone(), truncated]).is_err());
    assert_eq!(
        (
            b.entity_count(),
            b.world().archetypes().count(),
            b.state_hash()
        ),
        before,
        "a refused record must leave no entity, archetype or value behind"
    );
    assert_eq!(b.ghost_count(), 0);
}

// --- saves ----------------------------------------------------------------

#[test]
fn snapshot_bytes_round_trip() {
    let mut a = sim();
    let saved = a.save();
    let bytes = saved.to_bytes().unwrap();
    let read = Snapshot::from_bytes(&bytes).unwrap();
    assert_eq!(read, saved);
    let hash = a.state_hash();
    a.tick(&TickInputs::new()).unwrap();
    a.despawn(Key(1)).unwrap();
    a.restore(&read).unwrap();
    assert_eq!(a.state_hash(), hash);
    assert_eq!(a.get::<Pos>(Key(3)), Some(Pos { x: 3, y: -1 }));

    let mut fresh = Simulation::new(Schedule::build(vec![]).unwrap(), 0);
    fresh.restore(&read).unwrap();
    assert_eq!(fresh.state_hash(), hash);
}

/// Byte offset of the column entry of `component` in the first archetype
/// that has it (format documented on `Snapshot::to_bytes`).
fn entry_of(bytes: &[u8], component: u32) -> usize {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let mut at = 28;
    for _ in 0..u32_at(24) {
        let n = u32_at(at + 8);
        at += 12;
        for _ in 0..n {
            if u32_at(at) == component {
                return at;
            }
            at += 28 + u64_at(at + 20) as usize;
        }
    }
    panic!("component {component} not in snapshot");
}

fn restore_bytes(bytes: &[u8]) -> Result<(), SimError> {
    let mut b = sim();
    let before = b.state_hash();
    let result = Snapshot::from_bytes(bytes).and_then(|s| b.restore(&s));
    assert_eq!(b.state_hash(), before, "a refused save changed the state");
    result
}

#[test]
fn malformed_saves_are_refused() {
    let bytes = sim().save().to_bytes().unwrap();
    let hp = entry_of(&bytes, Hp::id());

    // Truncated anywhere: header, table or column bytes.
    for cut in [3, 20, hp + 10, bytes.len() - 1] {
        assert!(matches!(
            restore_bytes(&bytes[..cut]),
            Err(SimError::BadSnapshot { .. })
        ));
    }
    // Trailing bytes.
    let mut long = bytes.clone();
    long.push(0);
    assert!(matches!(
        restore_bytes(&long),
        Err(SimError::BadSnapshot { .. })
    ));
    // Another format version.
    let mut version = bytes.clone();
    version[4] = 2;
    assert!(matches!(
        restore_bytes(&version),
        Err(SimError::BadSnapshot { .. })
    ));

    // Changed layout version (fields of Hp changed since the save).
    let mut changed = bytes.clone();
    changed[hp + 12] ^= 1;
    assert!(matches!(
        restore_bytes(&changed),
        Err(SimError::Layout(LayoutError::LayoutChanged { component, .. })) if component == Hp::id()
    ));
    // Wrong alignment.
    let mut align = bytes.clone();
    align[hp + 8] = 8;
    assert!(matches!(
        restore_bytes(&align),
        Err(SimError::Layout(LayoutError::WrongAlignment {
            saved: 8,
            current: 4,
            ..
        }))
    ));
    // Wrong size (stride says 8 per row).
    let mut size = bytes.clone();
    size[hp + 4] = 8;
    assert!(matches!(
        restore_bytes(&size),
        Err(SimError::Layout(LayoutError::WrongSize {
            expected: 4,
            got: 8,
            ..
        }))
    ));
    // Wrong component: the column says it is Pos's id, out of order.
    let mut component = bytes.clone();
    component[hp..hp + 4].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    assert!(restore_bytes(&component).is_err());
}

#[test]
fn snapshot_column_shorter_than_its_rows_is_refused() {
    let bytes = sim().save().to_bytes().unwrap();
    // Row count of the first archetype one higher than its columns hold.
    let mut rows = bytes.clone();
    rows[28] += 1;
    assert!(matches!(
        restore_bytes(&rows),
        Err(SimError::Layout(LayoutError::Truncated { .. }))
    ));
}

// --- layout identity ------------------------------------------------------

#[test]
fn layout_hash_changes_with_any_field() {
    let meta = |fields: Vec<FieldMeta>| ComponentMeta {
        id: 1,
        name: "m".into(),
        size: 8,
        align: 4,
        stride: 8,
        pod: true,
        fields: fields.into(),
    };
    let base = meta(vec![FieldMeta::new("x", 0, 4), FieldMeta::new("y", 4, 4)]);
    assert_eq!(layout_hash(&base), layout_hash(&base.clone()));
    for other in [
        meta(vec![FieldMeta::new("y", 0, 4), FieldMeta::new("x", 4, 4)]),
        meta(vec![FieldMeta::new("x", 0, 8)]),
        meta(vec![]),
        ComponentMeta {
            align: 8,
            ..base.clone()
        },
        ComponentMeta {
            pod: false,
            ..base.clone()
        },
    ] {
        assert_ne!(layout_hash(&base), layout_hash(&other), "{other:?}");
    }
}

#[test]
fn malformed_external_layouts_are_refused_without_panicking() {
    let bad = |fields: Vec<FieldMeta>, align: usize, stride: usize| {
        try_register_external_component("test.raw.bad", 8, align, stride, fields, true)
    };
    for result in [
        bad(vec![FieldMeta::new("past_end", 6, 4)], 4, 8),
        bad(
            vec![FieldMeta::new("a", 0, 4), FieldMeta::new("b", 2, 4)],
            4,
            8,
        ),
        bad(vec![], 3, 9),
        bad(vec![], 4, 4),
        bad(vec![], 4, 10),
        bad(vec![FieldMeta::new("huge", usize::MAX, 2)], 4, 8),
    ] {
        assert!(
            matches!(result, Err(LayoutError::BadLayout { .. })),
            "{result:?}"
        );
    }
    // Nothing was registered by the refusals.
    assert!(latch_core::ecs::meta_of_name("test.raw.bad").is_none());
    // A clashing re-registration of a Rust component's name is refused too.
    let _ = Hp::id();
    assert!(matches!(
        try_register_external_component("test.raw.hp", 8, 4, 8, vec![], true),
        Err(LayoutError::BadLayout { .. })
    ));
}

// --- undeclared fields ----------------------------------------------------

/// Two fields and no field list: the engine cannot see inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Opaque {
    a: i32,
    b: i32,
}
define_component!(Opaque, "test.raw.opaque");

#[test]
fn undeclared_fields_stay_inside_the_process() {
    let value = Opaque { a: 1, b: 2 };
    let mut a = Simulation::new(Schedule::build(vec![]).unwrap(), 0);
    a.spawn(Key(1), EntityBuilder::new().with(value)).unwrap();

    // Rollback and hand-over work.
    let saved = a.save();
    a.restore(&saved).unwrap();
    let mut b = Simulation::new(Schedule::build(vec![]).unwrap(), 0);
    b.insert(&a.record(Key(1)).unwrap()).unwrap();
    assert_eq!(b.get::<Opaque>(Key(1)), Some(value));

    // Bytes from or for outside do not, and a save fails when it is
    // written, not when it is loaded.
    let refused = |e: &LayoutError| matches!(e, LayoutError::FieldsNotDeclared { component, .. } if *component == Opaque::id());
    assert!(matches!(saved.to_bytes(), Err(SimError::Layout(e)) if refused(&e)));
    let mut inputs = TickInputs::new();
    let set = inputs.set_raw(Key(1), Opaque::id(), &[0; 8]);
    assert!(refused(&set.unwrap_err()));
    assert!(matches!(
        EntityBuilder::new().with_raw_bytes(Opaque::id(), vec![0; 8]),
        Err(EntityBuilderError::Layout(e)) if refused(&e)
    ));
}

#[test]
fn saves_with_a_missing_or_repeated_key_are_refused() {
    let bytes = sim().save().to_bytes().unwrap();
    let key = entry_of(&bytes, Key::id());
    // The first archetype with a key: give two rows the same one, or, if it
    // holds one row, use the other archetype.
    let mut at = key;
    let rows = |at: usize| u64::from_le_bytes(bytes[at + 20..at + 28].try_into().unwrap()) / 8;
    if rows(at) < 2 {
        let id = Key::id().to_le_bytes();
        at = (key + 28..bytes.len() - 28)
            .find(|&i| bytes[i..i + 4] == id && rows(i) == 3)
            .unwrap();
    }
    let mut twice = bytes.clone();
    twice.copy_within(at + 28..at + 36, at + 36);
    assert!(matches!(
        restore_bytes(&twice),
        Err(SimError::DuplicateKey { .. })
    ));

    // One archetype of one row that holds only an `Hp`.
    let mut keyless = bytes[..24].to_vec();
    keyless.extend(1u32.to_le_bytes());
    keyless.extend(1u64.to_le_bytes());
    keyless.extend(1u32.to_le_bytes());
    let hp = entry_of(&bytes, Hp::id());
    keyless.extend(&bytes[hp..hp + 20]);
    keyless.extend(4u64.to_le_bytes());
    keyless.extend([0; 4]);
    assert!(matches!(
        restore_bytes(&keyless),
        Err(SimError::BadSnapshot { .. })
    ));
}

// --- a component gains a field (docs/system-scheduler.md) -----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct MoverV1 {
    vel: [i32; 3],
}
define_component!(MoverV1 { vel }, "test.raw.mover");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Mover {
    vel: [i32; 3],
    frac: [i8; 3],
    spare: u8,
}
define_component!(Mover { vel, frac, spare }, "test.raw.mover.2");

#[test]
fn an_old_save_is_carried_over_when_a_component_gains_a_field() {
    let mut old = sim();
    old.spawn(
        Key(20),
        EntityBuilder::new()
            .with(MoverV1 { vel: [1, 2, 3] })
            .with(Hp(5)),
    )
    .unwrap();
    old.tick(&TickInputs::new()).unwrap();
    let file = old.save().to_bytes().unwrap();

    let mut sim = Simulation::new(Schedule::build(vec![]).unwrap(), 0);
    sim.restore(&Snapshot::from_bytes(&file).unwrap()).unwrap();
    for key in sim.keys() {
        let Some(v1) = sim.get::<MoverV1>(key) else {
            continue;
        };
        let new = EntityBuilder::new().with(Mover {
            vel: v1.vel,
            frac: [0; 3],
            spare: 0,
        });
        let mut record = sim.take(key).unwrap();
        record.components.retain(|(id, _)| *id != MoverV1::id());
        for new in new.build().unwrap().components() {
            record
                .components
                .push((new.component_id(), new.bytes().to_vec()));
        }
        sim.insert(&record).unwrap();
    }

    assert_eq!(sim.tick_number(), 1);
    assert_eq!(sim.entity_count(), old.entity_count());
    assert_eq!(sim.get::<MoverV1>(Key(20)), None);
    assert_eq!(sim.get::<Hp>(Key(20)), Some(Hp(5)));
    let moved = sim.get::<Mover>(Key(20)).unwrap();
    assert_eq!((moved.vel, moved.frac), ([1, 2, 3], [0; 3]));
    // The new save reads back.
    let again = sim.save().to_bytes().unwrap();
    sim.restore(&Snapshot::from_bytes(&again).unwrap()).unwrap();
}
