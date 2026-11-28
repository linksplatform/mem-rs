//! Small helpers shared by the memory backends and available for custom ones.

use {
    crate::{raw_mem::uninit, raw_place::RawPlace},
    std::{
        fmt::{self, DebugStruct, Formatter},
        mem::MaybeUninit,
        ops::{Bound, Range, RangeBounds},
        ptr,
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

/// Initializes `addition` slots after the first `*len` with `fill`, then
/// raises `*len` and returns the new elements: the growth step shared by
/// every backend.
///
/// `fill` receives `inited` and the pair `(initialized prefix, new tail)`.
/// If `fill` panics, `*len` is unchanged, so the partially written tail is
/// leaked instead of being exposed or dropped.
///
/// # Panics
/// Panics if `*len + addition` exceeds `slots.len()`.
///
/// # Safety
/// The first `*len` slots and the first `inited` slots of the tail must be
/// initialized, and `fill` must initialize the rest of the tail.
pub unsafe fn fill_slots<'a, T>(
    slots: &'a mut [MaybeUninit<T>],
    len: &mut usize,
    addition: usize,
    inited: usize,
    fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
) -> &'a mut [T] {
    let (initialized, rest) = slots.split_at_mut(*len);
    let tail = &mut rest[..addition];
    // SAFETY: the caller guarantees that the prefix is initialized.
    fill(inited, (unsafe { uninit::assume_init_mut(initialized) }, &mut *tail));
    *len += addition;
    // SAFETY: the caller guarantees that `fill` initialized the tail.
    unsafe { uninit::assume_init_mut(tail) }
}

/// Drops the slots after the first `new_len` of the `*len` initialized
/// ones, like `Vec::truncate`: the truncation step shared by every backend.
///
/// `*len` is lowered before the tail is dropped, so a panicking destructor
/// leaks the rest of the tail instead of dropping it twice.
///
/// # Safety
/// The first `*len` slots must be initialized.
pub unsafe fn truncate_slots<T>(slots: &mut [MaybeUninit<T>], len: &mut usize, new_len: usize) {
    let old_len = *len;
    if new_len >= old_len {
        return;
    }
    *len = new_len;
    // SAFETY: the caller guarantees that the slots up to `old_len` are
    // initialized, and they are no longer counted as such.
    unsafe { ptr::drop_in_place(uninit::assume_init_mut(&mut slots[new_len..old_len])) };
}
