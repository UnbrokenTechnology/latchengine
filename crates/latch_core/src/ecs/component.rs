//! Component metadata and registration infrastructure.
//!
//! This module underpins the dynamic ECS component model. It exposes
//! a global registry keyed by stable `ComponentId`s so that runtime
//! systems (Rust, scripting, tooling) can consistently reason about
//! component layouts.

use once_cell::sync::OnceCell;

pub use once_cell::sync::OnceCell as __ComponentOnceCell;
use std::{
    any::{type_name, TypeId},
    collections::HashMap,
    fmt,
    sync::RwLock,
};

use super::layout::{check_layout, LayoutError};

/// Unique identifier assigned to each registered component.
pub type ComponentId = u32;

/// Metadata for a single field inside a component layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldMeta {
    pub name: Box<str>,
    pub offset: usize,
    pub size: usize,
}

impl FieldMeta {
    #[inline]
    pub fn new(name: impl Into<Box<str>>, offset: usize, size: usize) -> Self {
        Self {
            name: name.into(),
            offset,
            size,
        }
    }
}

/// Full runtime metadata for a component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentMeta {
    pub id: ComponentId,
    pub name: Box<str>,
    pub size: usize,
    pub align: usize,
    pub stride: usize,
    pub pod: bool,
    pub fields: Box<[FieldMeta]>,
}

impl ComponentMeta {
    #[inline]
    fn handle(&self) -> ComponentHandle {
        ComponentHandle {
            id: self.id,
            size: self.size,
            align: self.align,
            stride: self.stride,
            pod: self.pod,
        }
    }
}

/// Lightweight handle cached by systems once registration succeeds.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ComponentHandle {
    pub id: ComponentId,
    pub size: usize,
    pub align: usize,
    pub stride: usize,
    pub pod: bool,
}

impl ComponentHandle {
    #[inline]
    pub fn bytes_per_element(&self) -> usize {
        self.stride
    }
}

#[derive(Default)]
struct Registry {
    by_id: HashMap<ComponentId, ComponentMeta>,
    by_name: HashMap<Box<str>, ComponentId>,
    rust_types: HashMap<ComponentId, (TypeId, &'static str)>,
}

static REGISTRY: OnceCell<RwLock<Registry>> = OnceCell::new();

fn registry_mut() -> std::sync::RwLockWriteGuard<'static, Registry> {
    REGISTRY
        .get_or_init(|| RwLock::new(Registry::default()))
        .write()
        .expect("component registry poisoned")
}

/// Component names are part of the save/replay schema. FNV-1a over UTF-8
/// gives the same u32 on every platform. Never probe for another slot on
/// collision, since that would make registration order observable.
fn name_id(name: &str) -> ComponentId {
    name.bytes().fold(0x811c9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
    })
}

fn register_internal(
    meta: ComponentMeta,
    rust_type: Option<(TypeId, &'static str)>,
) -> ComponentHandle {
    try_register_internal(meta, rust_type).unwrap_or_else(|e| panic!("{e}"))
}

fn try_register_internal(
    meta: ComponentMeta,
    rust_type: Option<(TypeId, &'static str)>,
) -> Result<ComponentHandle, LayoutError> {
    check_layout(&meta)?;
    let id = meta.id;
    let name = meta.name.as_ref();
    let refuse = |reason: String| LayoutError::BadLayout {
        name: name.into(),
        reason: reason.into(),
    };

    let mut reg = registry_mut();
    if let Some(&old_id) = reg.by_name.get(name) {
        let existing = &reg.by_id[&old_id];
        let conflict = if id != old_id {
            Some(format!("already uses id {old_id}, requested {id}"))
        } else if existing != &meta {
            Some("registered with conflicting layout".to_owned())
        } else if let Some((new, second)) = rust_type {
            let (old, first) = *reg.rust_types.entry(id).or_insert((new, second));
            (old != new).then(|| format!("names two Rust types: {first} and {second}"))
        } else {
            None
        };
        // A rejected registration must not poison the process-wide lock.
        drop(reg);
        if let Some(reason) = conflict {
            return Err(refuse(format!("component '{name}' {reason}")));
        }
        return Ok(meta.handle());
    }
    if let Some(existing) = reg.by_id.get(&id) {
        let first = existing.name.clone();
        drop(reg);
        return Err(refuse(format!("component id {id} conflicts between '{first}' and '{name}'; choose a unique name or explicit id")));
    }
    if let Some(info) = rust_type {
        reg.rust_types.insert(id, info);
    }
    reg.by_name.insert(meta.name.clone(), meta.id);
    reg.by_id.insert(meta.id, meta.clone());
    Ok(meta.handle())
}

/// Register a Rust-side component layout.
pub fn register_component(
    name: &str,
    size: usize,
    align: usize,
    stride: usize,
    pod: bool,
    fields: Vec<FieldMeta>,
) -> ComponentHandle {
    register_component_with_id(name_id(name), name, size, align, stride, pod, fields)
}

/// Register an externally-described component (e.g. scripting, tooling).
pub fn register_external_component_with_fields(
    name: &str,
    size: usize,
    align: usize,
    stride: usize,
    fields: Vec<FieldMeta>,
    pod: bool,
) -> ComponentHandle {
    register_component_with_id(name_id(name), name, size, align, stride, pod, fields)
}

/// Register a component described from outside Rust (a script, a tool, a
/// save), returning an error instead of panicking when the layout is
/// malformed (bad alignment, stride, fields out of bounds or overlapping)
/// or conflicts with an earlier registration of the same name or id.
pub fn try_register_external_component(
    name: &str,
    size: usize,
    align: usize,
    stride: usize,
    fields: Vec<FieldMeta>,
    pod: bool,
) -> Result<ComponentHandle, LayoutError> {
    try_register_internal(
        ComponentMeta {
            id: name_id(name),
            name: name.into(),
            size,
            align,
            stride,
            pod,
            fields: fields.into(),
        },
        None,
    )
}

/// Register a Rust component with an explicit, stable component id.
pub fn register_component_with_id(
    id: ComponentId,
    name: &str,
    size: usize,
    align: usize,
    stride: usize,
    pod: bool,
    fields: Vec<FieldMeta>,
) -> ComponentHandle {
    register_internal(
        ComponentMeta {
            id,
            name: name.into(),
            size,
            align,
            stride,
            pod,
            fields: fields.into(),
        },
        None,
    )
}

/// Run `f` on the registered metadata of `id` without cloning it.
pub(crate) fn with_meta<R>(id: ComponentId, f: impl FnOnce(&ComponentMeta) -> R) -> Option<R> {
    let lock = REGISTRY.get()?;
    let reg = lock.read().ok()?;
    reg.by_id.get(&id).map(f)
}

/// Retrieve metadata by id.
pub fn meta_of(id: ComponentId) -> Option<ComponentMeta> {
    REGISTRY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|reg| reg.by_id.get(&id).cloned())
}

/// Retrieve metadata by name.
pub fn meta_of_name(name: &str) -> Option<ComponentMeta> {
    REGISTRY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|reg| {
            reg.by_name
                .get(name)
                .and_then(|id| reg.by_id.get(id))
                .cloned()
        })
}

/// Resolve a handle by name, panicking if not registered.
pub fn handle_of_name(name: &str) -> ComponentHandle {
    meta_of_name(name)
        .unwrap_or_else(|| panic!("component '{}' not registered", name))
        .handle()
}

/// Trait implemented by Rust-native component types.
pub trait Component: 'static + Send + Sync {
    const NAME: &'static str;
    /// Override only to preserve a preassigned schema ID.
    const EXPLICIT_ID: Option<ComponentId> = None;

    /// Override to mark components that drop resources.
    fn is_pod() -> bool {
        true
    }

    /// Provide compile-time field metadata (optional).
    fn fields() -> Vec<FieldMeta> {
        Vec::new()
    }

    /// Register the component layout and return its handle.
    fn register_layout() -> ComponentHandle
    where
        Self: Sized,
    {
        let size = std::mem::size_of::<Self>();
        let align = std::mem::align_of::<Self>();
        let stride = size.next_multiple_of(align);
        register_internal(
            ComponentMeta {
                id: Self::EXPLICIT_ID.unwrap_or_else(|| name_id(Self::NAME)),
                name: Self::NAME.into(),
                size,
                align,
                stride,
                pod: Self::is_pod(),
                fields: Self::fields().into(),
            },
            Some((TypeId::of::<Self>(), type_name::<Self>())),
        )
    }

    /// Lazily registered handle of this type.
    ///
    /// Each implementor must cache its handle in a static of its own (see
    /// `define_component!`). A static inside a default method would be one
    /// static shared by every implementor.
    fn handle() -> ComponentHandle
    where
        Self: Sized;

    #[inline]
    fn id() -> ComponentId
    where
        Self: Sized,
    {
        Self::handle().id
    }
}

/// Define a plain-data component.
///
/// List the fields, `define_component!(Pos { x, y }, "my_room.Pos")`, for
/// every component that is saved to bytes or set from raw bytes. The
/// compiler then refuses a forgotten field, padding, and a field type that
/// is not valid for every bit pattern (see [`RawField`](crate::ecs::RawField)),
/// and saves notice a changed, moved or renamed field. A tuple struct lists
/// its indices: `Score { 0 }`.
///
/// Without the list, `define_component!(Pos, "my_room.Pos")`, the component
/// works inside one process (ticks, `save`/`restore`, hand-overs), but bytes
/// from outside are refused with `LayoutError::FieldsNotDeclared`.
///
/// An explicit id goes before the name.
///
/// ```
/// #[derive(Clone, Copy)]
/// #[repr(C)]
/// struct Heat { now: i32, limit: i32 }
/// latch_core::define_component!(Heat { now, limit }, "my_room.Heat");
/// ```
/// A forgotten field does not compile:
/// ```compile_fail,E0027
/// #[derive(Clone, Copy)]
/// #[repr(C)]
/// struct Heat { now: i32, limit: i32 }
/// latch_core::define_component!(Heat { now }, "my_room.Heat");
/// ```
/// Nor does padding (three bytes after `on`):
/// ```compile_fail,E0080
/// #[derive(Clone, Copy)]
/// #[repr(C)]
/// struct Heat { now: i32, on: u8 }
/// latch_core::define_component!(Heat { now, on }, "my_room.Heat");
/// ```
/// Nor a type with invalid bit patterns:
/// ```compile_fail,E0277
/// #[derive(Clone, Copy)]
/// #[repr(C)]
/// struct Heat { on: bool }
/// latch_core::define_component!(Heat { on }, "my_room.Heat");
/// ```
#[macro_export]
macro_rules! define_component {
    ($ty:ident { $($field:tt),+ $(,)? }, $name:expr) => {
        impl $crate::ecs::Component for $ty {
            const NAME: &'static str = $name;
            $crate::__component_fields!($ty { $($field),+ });
        }
        $crate::__component_raw!($ty { $($field),+ });

        impl $ty {
            pub fn component_id() -> $crate::ecs::ComponentId {
                <$ty as $crate::ecs::Component>::id()
            }
        }
    };

    ($ty:ident { $($field:tt),+ $(,)? }, $id:expr, $name:expr) => {
        impl $crate::ecs::Component for $ty {
            const NAME: &'static str = $name;
            const EXPLICIT_ID: Option<$crate::ecs::ComponentId> = Some($id);
            $crate::__component_fields!($ty { $($field),+ });
        }
        $crate::__component_raw!($ty { $($field),+ });

        impl $ty {
            pub const ID: $crate::ecs::ComponentId = $id;

            pub fn component_id() -> $crate::ecs::ComponentId {
                <$ty as $crate::ecs::Component>::id()
            }
        }
    };

    ($ty:ty, $name:expr) => {
        impl $crate::ecs::Component for $ty {
            const NAME: &'static str = $name;

            fn handle() -> $crate::ecs::ComponentHandle {
                static HANDLE: $crate::ecs::__ComponentOnceCell<$crate::ecs::ComponentHandle> =
                    $crate::ecs::__ComponentOnceCell::new();
                *HANDLE.get_or_init(<$ty as $crate::ecs::Component>::register_layout)
            }
        }

        impl $ty {
            pub fn component_id() -> $crate::ecs::ComponentId {
                <$ty as $crate::ecs::Component>::id()
            }
        }
    };

    ($ty:ty, $id:expr, $name:expr) => {
        impl $crate::ecs::Component for $ty {
            const NAME: &'static str = $name;

            const EXPLICIT_ID: Option<$crate::ecs::ComponentId> = Some($id);

            fn handle() -> $crate::ecs::ComponentHandle {
                static HANDLE: $crate::ecs::__ComponentOnceCell<$crate::ecs::ComponentHandle> =
                    $crate::ecs::__ComponentOnceCell::new();
                *HANDLE.get_or_init(<$ty as $crate::ecs::Component>::register_layout)
            }
        }

        impl $ty {
            pub const ID: $crate::ecs::ComponentId = $id;

            pub fn component_id() -> $crate::ecs::ComponentId {
                <$ty as $crate::ecs::Component>::id()
            }
        }
    };
}

/// The methods of a `Component` impl with declared fields.
#[doc(hidden)]
#[macro_export]
macro_rules! __component_fields {
    ($ty:ident { $($field:tt),+ }) => {
        fn fields() -> Vec<$crate::ecs::FieldMeta> {
            vec![$($crate::ecs::FieldMeta::new(
                stringify!($field),
                ::core::mem::offset_of!($ty, $field),
                $crate::ecs::__field_size(|v: &$ty| &v.$field),
            )),+]
        }

        fn handle() -> $crate::ecs::ComponentHandle {
            static HANDLE: $crate::ecs::__ComponentOnceCell<$crate::ecs::ComponentHandle> =
                $crate::ecs::__ComponentOnceCell::new();
            *HANDLE.get_or_init(<$ty as $crate::ecs::Component>::register_layout)
        }
    };
}

/// Compile-time proof that a component with declared fields is raw data.
#[doc(hidden)]
#[macro_export]
macro_rules! __component_raw {
    ($ty:ident { $($field:tt),+ }) => {
        const _: () = {
            // Every field is listed.
            #[allow(dead_code)]
            fn every_field_is_listed(v: $ty) {
                let $ty { $($field: _),+ } = v;
            }
            // Together they cover every byte.
            let mut covered = 0;
            $(covered += $crate::ecs::__field_size(|v: &$ty| &v.$field);)+
            assert!(
                covered == ::core::mem::size_of::<$ty>(),
                "component has padding bytes: reorder its fields or name the gap as a field"
            );
        };
        // SAFETY: `__field_size` accepts only `RawField` fields, and the
        // checks above show that they are all of the type's bytes.
        unsafe impl $crate::ecs::RawField for $ty {}
    };
}

impl fmt::Display for ComponentMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ComponentMeta {{ id: {}, name: {}, size: {}, align: {}, stride: {}, pod: {} }}",
            self.id, self.name, self.size, self.align, self.stride, self.pod
        )
    }
}
