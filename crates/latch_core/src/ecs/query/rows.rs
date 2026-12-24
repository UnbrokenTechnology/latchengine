use crate::ecs::{ArchetypeStorage, ColumnError, Component};
use crate::Key;

/// One page of rows of one archetype, for building a view.
pub struct Rows<'a> {
    pub(super) storage: &'a ArchetypeStorage,
    pub(super) page: usize,
}

impl<'a> Rows<'a> {
    /// The key of each row.
    pub fn keys(&self) -> Result<&'a [Key], ColumnError> {
        Ok(self.read::<Key>()?.unwrap_or(&[]))
    }

    /// `T` of each row, or `None` if these entities have no `T`. A view may
    /// read only its own component and what it lists in `also_reads`.
    pub fn read<T: Component>(&self) -> Result<Option<&'a [T]>, ColumnError> {
        let Ok(column) = self.storage.column(T::id()) else {
            return Ok(None);
        };
        column
            .slice_read_typed::<T>(column.page_range(self.page))
            .map(Some)
    }
}
