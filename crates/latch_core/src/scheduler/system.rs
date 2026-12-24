//! A system: declared access plus the code that runs.

use super::{
    command::Command, AccessError, Chunk, DeclaredStream, Key, RandomStream, Rolls, TickInfo,
};
use crate::ecs::{Component, ComponentId, World};
use crate::events::{Event, Occurred};
use std::error::Error;

/// Error type a world system may return.
pub type SystemError = Box<dyn Error + Send + Sync>;

pub(crate) type RowFn = Box<dyn Fn(&Chunk<'_>) -> Result<(), AccessError> + Send + Sync>;
pub(crate) type WorldFn = Box<
    dyn FnMut(&mut World, &World, &TickInfo, &mut WorldOutput<'_>) -> Result<(), SystemError>
        + Send
        + Sync,
>;

/// A world system queues the same facts and end-of-tick removals as row systems.
pub struct WorldOutput<'a> {
    pub(crate) info: &'a TickInfo,
    pub(crate) system: usize,
    pub(crate) name: &'a str,
    pub(crate) streams: &'a [DeclaredStream],
    pub(crate) commands: &'a mut Vec<Command>,
    pub(crate) events: &'a mut Vec<Occurred>,
}
impl WorldOutput<'_> {
    pub fn emit<E: Event>(&mut self, entity: Key, event: E) {
        self.events
            .push(Occurred::new(self.info.tick, entity, self.system, event));
    }
    pub fn despawn(&mut self, key: Key) {
        self.commands.push(Command::Despawn(key));
    }
    /// As [`Chunk::rolls`].
    pub fn rolls<S: RandomStream>(&self) -> Result<Rolls, AccessError> {
        Rolls::declared::<S>(self.name, self.streams, self.info)
    }
}

pub(crate) enum SystemCode {
    /// Called once per tile of owned rows, in parallel.
    Rows(RowFn),
    /// Called once per tick with the owned world and the border copies.
    World(WorldFn),
}

/// One system: a name, what it reads and writes, and its code.
///
/// ```ignore
/// let movement = System::new("movement")
///     .reads::<Velocity>()
///     .writes::<Position>()
///     .each(|chunk| {
///         let vel = chunk.read::<Velocity>()?;
///         for (p, v) in chunk.write::<Position>()?.iter_mut().zip(vel) {
///             p.x += v.x;
///         }
///         Ok(())
///     });
/// ```
///
/// * `reads::<T>()`: the system reads `T` of the rows it runs over. It runs
///   over every owned entity that has all its read and written components.
/// * `writes::<T>()`: the system changes `T` of those rows. A write view
///   starts as the current value (read-modify-write).
/// * `looks_up::<T>()`: the system reads `T` of other entities by
///   [`Key`](super::Key), which may be border copies owned by another server.
///   It does not narrow the rows the system runs over.
/// * `rolls::<S>()`: the system rolls random numbers from stream `S`, and
///   no other system does.
pub struct System {
    pub(crate) name: String,
    pub(crate) reads: Vec<ComponentId>,
    pub(crate) writes: Vec<ComponentId>,
    pub(crate) lookups: Vec<ComponentId>,
    pub(crate) streams: Vec<DeclaredStream>,
    pub(crate) code: Option<SystemCode>,
}

impl System {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            reads: Vec::new(),
            writes: Vec::new(),
            lookups: Vec::new(),
            streams: Vec::new(),
            code: None,
        }
    }

    pub fn reads<T: Component>(mut self) -> Self {
        self.reads.push(T::id());
        self
    }

    pub fn writes<T: Component>(mut self) -> Self {
        self.writes.push(T::id());
        self
    }

    pub fn looks_up<T: Component>(mut self) -> Self {
        self.lookups.push(T::id());
        self
    }

    pub fn rolls<S: RandomStream>(mut self) -> Self {
        self.streams.push(DeclaredStream::of::<S>());
        self
    }

    /// Declare access by component id (for script and external components).
    pub fn access(
        mut self,
        reads: &[ComponentId],
        writes: &[ComponentId],
        lookups: &[ComponentId],
    ) -> Self {
        self.reads.extend_from_slice(reads);
        self.writes.extend_from_slice(writes);
        self.lookups.extend_from_slice(lookups);
        self
    }

    /// Run `f` on every tile of matching owned rows. Tiles of one tick run
    /// in parallel and in any order, so `f` must not keep state between
    /// calls: it is `Fn`, and the result must depend only on the chunk.
    pub fn each<F>(mut self, f: F) -> Self
    where
        F: Fn(&Chunk<'_>) -> Result<(), AccessError> + Send + Sync + 'static,
    {
        self.code = Some(SystemCode::Rows(Box::new(f)));
        self
    }

    /// Run `f` once per tick with the owned world, for code that needs whole
    /// archetypes at once, such as the collision resolver.
    ///
    /// The scheduler cannot check what `f` touches. It must read only the
    /// current buffer of its declared components and write only the next
    /// buffer of its declared writes (which start as the current values),
    /// must not swap buffers, spawn or despawn, and may keep only scratch
    /// state that cannot change a result. It sees no border copies; see
    /// `run_world_with_copies`.
    pub fn run_world<F>(self, mut f: F) -> Self
    where
        F: FnMut(&mut World, &TickInfo) -> Result<(), SystemError> + Send + Sync + 'static,
    {
        self.run_world_with_copies(move |world, _, info| f(world, info))
    }

    /// As `run_world`, and `f` also gets the border copies (second
    /// argument): other servers' entities as they were at the start of the
    /// tick. Declare every component read from them with `looks_up`, so the
    /// schedule rejects a system that changes it earlier in the tick: the
    /// copies would not have that change.
    pub fn run_world_with_copies<F>(mut self, f: F) -> Self
    where
        F: FnMut(&mut World, &World, &TickInfo) -> Result<(), SystemError> + Send + Sync + 'static,
    {
        let mut run = f;
        self.code = Some(SystemCode::World(Box::new(
            move |world, copies, info, _| run(world, copies, info),
        )));
        self
    }

    /// Like run_world, with deterministic events, deferred despawns and
    /// random numbers.
    pub fn run_world_with_output(
        mut self,
        mut run: impl FnMut(&mut World, &TickInfo, &mut WorldOutput<'_>) -> Result<(), SystemError>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        self.code = Some(SystemCode::World(Box::new(
            move |world, _, info, output| run(world, info, output),
        )));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}
