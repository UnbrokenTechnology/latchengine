use super::{CopyMargin, Rows};
use crate::ecs::{ArchetypeStorage, ColumnError, Component, World};
use crate::Key;
use rayon::prelude::*;

/// What a view is built from: the entities of a server and its border
/// copies, as they are at the start of the tick.
pub struct ViewSource<'a> {
    worlds: [Option<&'a World>; 2],
    margin: CopyMargin,
}

impl<'a> ViewSource<'a> {
    /// All entities of one world, to build a view outside a tick.
    pub fn of(world: &'a World) -> Self {
        Self {
            worlds: [Some(world), None],
            margin: CopyMargin::default(),
        }
    }

    pub(crate) fn with_copies(world: &'a World, copies: &'a World, margin: CopyMargin) -> Self {
        Self {
            worlds: [Some(world), Some(copies)],
            margin,
        }
    }

    pub(super) fn margin(&self) -> CopyMargin {
        self.margin
    }

    /// Fill `out` with one item per entity that has `T`: `fill` gets a page
    /// of rows and the items to set, in parallel. Rows come in no
    /// particular order, which differs between servers: a view must sort by
    /// something that does not, with [`Key`] deciding ties.
    ///
    /// Memory is only allocated when there are more entities than before.
    pub fn gather<T: Component, E: Copy + Default + Send>(
        &self,
        out: &mut Vec<E>,
        fill: impl Fn(&Rows<'_>, &mut [E]) -> Result<(), ColumnError> + Sync,
    ) -> Result<(), ColumnError> {
        let count = self.storages::<T>().map(|s| s.entity_count()).sum();
        out.resize(count, E::default());
        let mut rest = out.as_mut_slice();
        for storage in self.storages::<T>() {
            let (items, others) = rest.split_at_mut(storage.entity_count());
            rest = others;
            items
                .par_chunks_mut(storage.rows_per_page())
                .enumerate()
                .try_for_each(|(page, items)| fill(&Rows { storage, page }, items))?;
        }
        Ok(())
    }

    fn storages<T: Component>(&self) -> impl Iterator<Item = &'a ArchetypeStorage> {
        self.worlds.into_iter().flatten().flat_map(|world| {
            world
                .archetypes_with(T::id())
                .iter()
                .filter_map(|&id| world.storage(id))
                .filter(|s| !s.is_empty() && s.column(Key::id()).is_ok())
        })
    }
}
