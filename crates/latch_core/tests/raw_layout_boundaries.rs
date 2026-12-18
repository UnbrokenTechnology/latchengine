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
define_component!(Hp, "test.raw.hp");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Pos {
    x: i32,
    y: i32,
}
define_component!(Pos, "test.raw.pos");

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
    let bytes = saved.to_bytes();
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
    let bytes = sim().save().to_bytes();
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
    let bytes = sim().save().to_bytes();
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
