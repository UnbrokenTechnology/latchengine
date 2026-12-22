use super::radix_sort::SortScratch;
use super::{Attribute, QueryView, ViewSource};
use crate::ecs::ColumnError;
use crate::Key;
use rayon::prelude::*;

/// The entities of each value of an [`Attribute`], such as "all orcs".
#[derive(Default)]
pub struct InvertedIndex {
    entries: Vec<(u64, Key)>,
    scratch: SortScratch<(u64, Key)>,
    keys: Vec<Key>,
    /// Each value that occurs and where its keys start, ascending.
    spans: Vec<(u64, u32)>,
}

impl InvertedIndex {
    /// Keys of all entities with this value, ascending.
    pub fn get(&self, value: u64) -> &[Key] {
        match self.spans.binary_search_by_key(&value, |span| span.0) {
            Ok(span) => self.keys_of(span),
            Err(_) => &[],
        }
    }

    /// Every value that occurs, ascending, with its entities.
    pub fn values(&self) -> impl ExactSizeIterator<Item = (u64, &[Key])> {
        (0..self.spans.len()).map(|span| (self.spans[span].0, self.keys_of(span)))
    }

    /// Number of entities.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn keys_of(&self, span: usize) -> &[Key] {
        let end = self
            .spans
            .get(span + 1)
            .map_or(self.keys.len(), |s| s.1 as usize);
        &self.keys[self.spans[span].1 as usize..end]
    }
}

impl<T: Attribute> QueryView<T> for InvertedIndex {
    fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError> {
        source.gather::<T, _>(&mut self.entries, |rows, out| {
            let values = rows.read::<T>()?.unwrap_or(&[]);
            for ((entry, value), &key) in out.iter_mut().zip(values).zip(rows.keys()?) {
                *entry = (value.attribute(), key);
            }
            Ok(())
        })?;
        self.scratch.sort(&mut self.entries, |entry| entry.1 .0);
        self.scratch.sort(&mut self.entries, |entry| entry.0);
        self.keys.resize(self.entries.len(), Key(0));
        self.keys
            .par_iter_mut()
            .zip(&self.entries)
            .with_min_len(4096)
            .for_each(|(key, entry)| *key = entry.1);
        self.spans.clear();
        for (at, entry) in self.entries.iter().enumerate() {
            if self.spans.last().is_none_or(|span| span.0 != entry.0) {
                self.spans.push((entry.0, at as u32));
            }
        }
        Ok(())
    }
}
