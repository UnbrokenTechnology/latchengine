//! Hands a system the views it declared, and no others.

use super::AccessError;
use crate::ecs::query::{QueryView, QueryViews, ViewId};
use crate::ecs::Component;

pub(super) fn declared<'a, T: Component, V: QueryView<T>>(
    system: &str,
    queries: &[ViewId],
    views: &'a QueryViews,
) -> Result<&'a V, AccessError> {
    let found = queries
        .contains(&ViewId::of::<T, V>())
        .then(|| views.get::<T, V>());
    found.flatten().ok_or_else(|| AccessError::UndeclaredQuery {
        system: system.to_owned(),
        view: std::any::type_name::<V>(),
        component: T::id(),
    })
}
