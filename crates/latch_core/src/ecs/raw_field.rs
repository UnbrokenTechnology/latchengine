//! Which types may be a field of a component carried as raw bytes.

/// Plain data that is valid for every bit pattern and has no padding, so
/// bytes from a script, the network or a save can become a value of it.
///
/// Implemented for the integers, floats and arrays of raw fields, and by
/// `define_component!` for components that list their fields.
///
/// # Safety
///
/// Every bit pattern must be a valid value (no `bool`, `char`, enum,
/// reference or `NonZero` inside) and no byte may be padding.
pub unsafe trait RawField: Copy + 'static {}

macro_rules! raw {
    ($($t:ty)*) => {
        // SAFETY: primitive numbers have no padding and no invalid values.
        $(unsafe impl RawField for $t {})*
    };
}
raw!(u8 u16 u32 u64 u128 i8 i16 i32 i64 i128 f32 f64);

// SAFETY: an array is its elements back to back.
unsafe impl<T: RawField, const N: usize> RawField for [T; N] {}

/// Size of the field `get` returns; compiles only for a [`RawField`].
#[doc(hidden)]
pub const fn __field_size<T, F: RawField>(_get: fn(&T) -> &F) -> usize {
    std::mem::size_of::<F>()
}
