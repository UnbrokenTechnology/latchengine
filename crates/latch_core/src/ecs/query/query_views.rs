use super::{Bvh, Limits, QueryView, SpatialGrid, StandardLimits, ViewSource};
use crate::ecs::{ColumnError, Component, ComponentId};
use crate::units::UNITS_PER_METER;
use crate::Position;
use std::any::{Any, TypeId};
use std::marker::PhantomData;

/// The query views components have opted in to, given to
/// [`Schedule::build_with_views`](crate::scheduler::Schedule::build_with_views).
///
/// ```ignore
/// let mut views = QueryViews::standard();
/// views.register::<Faction, _>(InvertedIndex::default());
/// let schedule = Schedule::build_with_views(systems, views)?;
/// ```
///
/// A registered view costs nothing until a system declares it with
/// [`System::queries`](crate::scheduler::System::queries).
#[derive(Default)]
pub struct QueryViews {
    views: Vec<Registered>,
    /// What the game said about its world.
    pub(crate) stated: Option<Limits>,
}

/// Names a view: the indexed component and the kind of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewId {
    pub component: ComponentId,
    kind: TypeId,
}

impl ViewId {
    pub fn of<T: Component, V: QueryView<T>>() -> Self {
        Self {
            component: T::id(),
            kind: TypeId::of::<V>(),
        }
    }
}

struct Registered {
    id: ViewId,
    /// All components it is built from, sorted.
    reads: Vec<ComponentId>,
    used: bool,
    view: Box<dyn AnyView>,
}

trait AnyView: Send + Sync {
    fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError>;
    fn view(&self) -> &dyn Any;
}

struct Typed<T, V>(V, PhantomData<fn() -> T>);

impl<T: Component, V: QueryView<T>> AnyView for Typed<T, V> {
    fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError> {
        self.0.build(source)
    }
    fn view(&self) -> &dyn Any {
        &self.0
    }
}

impl QueryViews {
    /// No views at all.
    pub fn new() -> Self {
        Self::default()
    }

    /// What every schedule has unless told otherwise: on [`Position`], a
    /// [`SpatialGrid`] with cells of 2 m and a [`Bvh`] of all characters,
    /// spheres and level boxes.
    pub fn standard() -> Self {
        let mut views = Self::new();
        views.register::<Position, _>(SpatialGrid::new(2 * UNITS_PER_METER as u32));
        views.register::<Position, _>(Bvh::default());
        views
    }

    /// Let systems query `T` through `view`. Replaces a view of the same
    /// kind on the same component, for example to choose another cell size.
    pub fn register<T: Component, V: QueryView<T>>(&mut self, view: V) -> &mut Self {
        let id = ViewId::of::<T, V>();
        let mut reads = view.also_reads();
        reads.push(T::id());
        reads.sort_unstable();
        reads.dedup();
        self.views.retain(|v| v.id != id);
        self.views.push(Registered {
            id,
            reads,
            used: false,
            view: Box::new(Typed::<T, V>(view, PhantomData)),
        });
        self
    }

    /// A system wants this view: build it from now on. Returns the
    /// components it is built from, or `None` if it is not registered.
    pub(crate) fn use_view(&mut self, id: ViewId) -> Option<&[ComponentId]> {
        let found = self.views.iter_mut().find(|v| v.id == id)?;
        found.used = true;
        Some(&found.reads)
    }

    /// The limits of the game's world. `None` if it said nothing and no
    /// system queries a view: then nothing depends on them.
    pub(crate) fn limits(&self) -> Option<Limits> {
        let standard = || {
            self.views
                .iter()
                .any(|v| v.used)
                .then(Limits::of::<StandardLimits>)
        };
        self.stated.or_else(standard)
    }

    pub(crate) fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError> {
        for found in self.views.iter_mut().filter(|v| v.used) {
            found.view.build(source)?;
        }
        Ok(())
    }

    pub(crate) fn get<T: Component, V: QueryView<T>>(&self) -> Option<&V> {
        let id = ViewId::of::<T, V>();
        let found = self.views.iter().find(|v| v.id == id && v.used)?;
        found.view.view().downcast_ref()
    }
}
