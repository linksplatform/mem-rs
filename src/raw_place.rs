//! [`RawPlace`]: the pointer, length and capacity bookkeeping shared by
//! heap-allocated and file-mapped memory.

use std::{
    alloc::Layout,
    fmt::{self, Formatter},
    marker::PhantomData,
    mem::{self, MaybeUninit},
    ptr::NonNull,
    slice,
};

use crate::utils;

/// A contiguous buffer described by a pointer, an initialized length and a
/// capacity, like the raw parts of a `Vec`.
///
/// Invariants:
/// - the first [`len`](Self::len) elements are initialized;
/// - the pointer is valid for [`capacity`](Self::capacity) elements;
/// - `len <= capacity`.
///
/// [`dangling`](Self::dangling) creates an empty place that upholds them, and
/// the only way to point it somewhere else is the unsafe
/// [`set_buffer`](Self::set_buffer). Every other method is therefore safe.
///
/// `RawPlace` never allocates or frees memory itself, so backends combine it
/// with an allocator ([`Alloc`](crate::Alloc)) or a memory map
/// ([`FileMapped`](crate::FileMapped)).
pub struct RawPlace<T> {
    ptr: NonNull<T>,
    len: usize,
    cap: usize,
    _marker: PhantomData<T>,
}

impl<T> RawPlace<T> {
    /// An empty place that points nowhere.
    pub const fn dangling() -> Self {
        Self { ptr: NonNull::dangling(), len: 0, cap: 0, _marker: PhantomData }
    }

    /// Number of initialized elements.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether no element is initialized.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of elements the buffer has room for.
    pub const fn capacity(&self) -> usize {
        self.cap
    }

    /// Pointer to the first element.
    pub const fn as_non_null(&self) -> NonNull<T> {
        self.ptr
    }

    /// The initialized elements.
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: the first `len` elements are initialized (type invariant).
        unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    /// The initialized elements.
    pub fn as_slice_mut(&mut self) -> &mut [T] {
        // SAFETY: the first `len` elements are initialized (type invariant).
        unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }

    /// The pointer and layout of the whole buffer, or `None` while the
    /// capacity is zero and nothing is allocated.
    pub fn current_memory(&self) -> Option<(NonNull<u8>, Layout)> {
        // Rust types always have a size that is a multiple of their
        // alignment, so the layout below cannot be invalid.
        const { assert!(mem::size_of::<T>().is_multiple_of(mem::align_of::<T>())) };

        if self.cap == 0 {
            return None;
        }
        // SAFETY: the layout was valid when the buffer of `cap` elements was
        // created, so it cannot overflow now.
        let layout = unsafe {
            Layout::from_size_align_unchecked(
                mem::size_of::<T>().unchecked_mul(self.cap),
                mem::align_of::<T>(),
            )
        };
        Some((self.ptr.cast(), layout))
    }

    /// Points the place to another buffer that holds the same initialized
    /// elements, for example after a reallocation or a remap.
    ///
    /// # Safety
    /// `ptr` must be valid for reads and writes of `cap` elements for as long
    /// as the place is used, `cap` must be at least [`len`](Self::len), and the
    /// first `len` elements at `ptr` must be initialized.
    pub unsafe fn set_buffer(&mut self, ptr: NonNull<T>, cap: usize) {
        debug_assert!(cap >= self.len, "the buffer must keep every initialized element");
        self.ptr = ptr;
        self.cap = cap;
    }

    /// Initializes `addition` elements after the initialized prefix with
    /// `fill` and returns them.
    ///
    /// `fill` receives `inited` and the pair `(initialized prefix, new tail)`.
    /// If `fill` panics, the length is unchanged, so the partially written
    /// tail is leaked instead of being exposed or dropped.
    ///
    /// # Safety
    /// `len + addition` must not exceed [`capacity`](Self::capacity), the
    /// first `inited` elements of the tail must already be initialized, and
    /// `fill` must initialize the rest of the tail.
    pub unsafe fn fill_tail(
        &mut self,
        addition: usize,
        inited: usize,
        fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
    ) -> &mut [T] {
        // Zero-sized types would need a capacity that is not backed by bytes.
        const { assert!(mem::size_of::<T>() != 0, "zero-sized types are not supported") };
        // SAFETY: the place is valid for `cap` elements, the first `len` are
        // initialized, and the caller guarantees the rest.
        unsafe {
            let slots =
                slice::from_raw_parts_mut(self.ptr.as_ptr().cast::<MaybeUninit<T>>(), self.cap);
            utils::fill_slots(slots, &mut self.len, addition, inited, fill)
        }
    }

    /// Drops the elements after the first `len`, like `Vec::truncate`.
    /// The capacity is unchanged.
    ///
    /// The length is lowered before the tail is dropped, so a panicking
    /// destructor leaks the rest of the tail instead of dropping it twice.
    pub fn truncate(&mut self, len: usize) {
        // SAFETY: the first `len` elements are initialized (type invariant).
        unsafe {
            let slots =
                slice::from_raw_parts_mut(self.ptr.as_ptr().cast::<MaybeUninit<T>>(), self.cap);
            utils::truncate_slots(slots, &mut self.len, len);
        }
    }

    /// The uninitialized slots after the elements, like
    /// `Vec::spare_capacity_mut`. Write them, then
    /// [`set_len`](Self::set_len) to count them as initialized.
    pub fn spare_capacity_mut(&mut self) -> &mut [MaybeUninit<T>] {
        // SAFETY: the place is valid for `cap` elements (type invariant).
        unsafe {
            slice::from_raw_parts_mut(self.ptr.as_ptr().add(self.len).cast(), self.cap - self.len)
        }
    }

    /// Sets the number of initialized elements, like `Vec::set_len`.
    ///
    /// # Safety
    /// `len` must not exceed [`capacity`](Self::capacity), and the first
    /// `len` elements must be initialized.
    pub unsafe fn set_len(&mut self, len: usize) {
        debug_assert!(len <= self.cap, "the length must fit the capacity");
        self.len = len;
    }

    /// Forgets the buffer and its elements without dropping them, leaving an
    /// empty dangling place.
    pub fn forget(&mut self) {
        *self = Self::dangling();
    }
}

impl<T> fmt::Debug for RawPlace<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "({:?}::{}/{})", self.ptr, self.len, self.cap)
    }
}

// SAFETY: `RawPlace` owns its elements like a `Vec`.
unsafe impl<T: Sync> Sync for RawPlace<T> {}
// SAFETY: `RawPlace` owns its elements like a `Vec`.
unsafe impl<T: Send> Send for RawPlace<T> {}
