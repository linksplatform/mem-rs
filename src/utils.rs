//! Small helpers shared by the memory backends and available for custom ones.

use {
    crate::raw_place::RawPlace,
    std::{
        fmt::{self, DebugStruct, Formatter},
        ops::{Bound, Range, RangeBounds},
    },
};

/// Starts a [`Formatter::debug_struct`] named `name`, prefixed with the
/// pointer, length and capacity of `place`.
pub fn debug_mem<'a, 'b: 'a, T>(
    f: &'a mut Formatter<'b>,
    place: &RawPlace<T>,
    name: &str,
) -> Result<DebugStruct<'a, 'b>, fmt::Error> {
    write!(f, "{place:?} ")?;
    Ok(f.debug_struct(name))
}

/// The length left after removing `count` of `len` elements.
///
/// # Panics
/// Panics if `count` is larger than `len`.
#[track_caller]
pub fn shrunk_len(len: usize, count: usize) -> usize {
    assert!(count <= len, "Tried to shrink {count} elements, but only {len} are initialized");
    len - count
}

/// Converts any range of `usize` to a `Range` within `0..len`, like the
/// unstable `slice::range`.
///
/// # Panics
/// Panics if the range is decreasing, overflows or ends after `len`.
#[track_caller]
pub fn range<R: RangeBounds<usize>>(range: R, len: usize) -> Range<usize> {
    let start = match range.start_bound() {
        Bound::Included(&n) => n,
        Bound::Excluded(&n) => n.checked_add(1).expect("range start overflow"),
        Bound::Unbounded => 0,
    };
    let end = match range.end_bound() {
        Bound::Included(&n) => n.checked_add(1).expect("range end overflow"),
        Bound::Excluded(&n) => n,
        Bound::Unbounded => len,
    };
    assert!(start <= end, "range start ({start}) > end ({end})");
    assert!(end <= len, "range end ({end}) > length ({len})");
    start..end
}
