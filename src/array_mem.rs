//! [`ArrayMem`]: fixed-capacity memory over any buffer of slots, on the
//! heap, inline, borrowed or in virtual memory.

use {
    crate::{
        Error::{CapacityOverflow, OverGrow},
        RawMem, Result, utils,
    },
    std::{
        fmt::{self, Formatter},
        mem::{ManuallyDrop, MaybeUninit},
        ptr,
    },
};

/// A buffer of possibly uninitialized slots that [`ArrayMem`] stores its
/// elements in.
///
/// Implemented for arrays, boxed slices, `Vec`s and mutable slices of
/// `MaybeUninit<T>`, and for [`VirtualSlots`](crate::VirtualSlots).
///
/// # Safety
/// Both methods must return the same slots with the same length every time,
/// so that what was written through [`slots_mut`](Self::slots_mut) is read
/// back by later calls, even after the value is moved.
pub unsafe trait Slots<T> {
    /// The slots, initialized or not.
    fn slots(&self) -> &[MaybeUninit<T>];
    /// The slots, initialized or not.
    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>];
}

// SAFETY: an array always holds the same `N` slots.
unsafe impl<T, const N: usize> Slots<T> for [MaybeUninit<T>; N] {
    fn slots(&self) -> &[MaybeUninit<T>] {
        self
    }

    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>] {
        self
    }
}

// SAFETY: a boxed slice never changes its contents or length by itself.
unsafe impl<T> Slots<T> for Box<[MaybeUninit<T>]> {
    fn slots(&self) -> &[MaybeUninit<T>] {
        self
    }

    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>] {
        self
    }
}

// SAFETY: the `Vec` is only reachable through `ArrayMem`, which never
// changes its length.
unsafe impl<T> Slots<T> for Vec<MaybeUninit<T>> {
    fn slots(&self) -> &[MaybeUninit<T>] {
        self
    }

    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>] {
        self
    }
}

// SAFETY: the slice is borrowed exclusively, so nothing else changes it.
unsafe impl<T> Slots<T> for &mut [MaybeUninit<T>] {
    fn slots(&self) -> &[MaybeUninit<T>] {
        self
    }

    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>] {
        self
    }
}

/// Fixed-capacity memory in a buffer of [`Slots`].
///
/// The first [`len`](RawMem::len) slots are initialized. Growing past the
/// capacity fails with [`OverGrow`] instead of reallocating, so the
/// elements never move.
///
/// The C# counterpart is `ArrayMemory`, a non-resizable memory.
///
/// ```
/// use platform_mem::{ArrayMem, Error, InlineMem, RawMem};
///
/// // On the heap, like `Vec::with_capacity`, but never reallocating.
/// let mut heap = ArrayMem::<u64>::with_capacity(4);
/// heap.grow_filled(3, 7)?;
/// assert!(matches!(heap.grow_filled(2, 0), Err(Error::OverGrow { .. })));
/// assert_eq!(heap[..], [7, 7, 7]);
///
/// // Inline, without any allocation; can be a `static` too.
/// let mut inline = InlineMem::<u8, 16>::new_inline();
/// inline.grow_from_slice(b"hello")?;
/// assert_eq!(&inline[..], b"hello");
/// # Ok::<_, platform_mem::Error>(())
/// ```
#[doc(alias = "ArrayMemory")]
#[doc(alias = "PreAlloc")]
#[doc(alias = "FixedMemory")]
pub struct ArrayMem<T, S: Slots<T> = Box<[MaybeUninit<T>]>> {
    slots: S,
    len: usize,
    _marker: std::marker::PhantomData<T>,
}

/// [`ArrayMem`] stored inline, without allocating.
pub type InlineMem<T, const N: usize> = ArrayMem<T, [MaybeUninit<T>; N]>;

/// [`ArrayMem`] over a borrowed buffer of slots.
pub type SliceMem<'a, T> = ArrayMem<T, &'a mut [MaybeUninit<T>]>;

impl<T, S: Slots<T>> ArrayMem<T, S> {
    /// Uses the slots of `slots` as uninitialized storage.
    pub const fn new(slots: S) -> Self {
        Self { slots, len: 0, _marker: std::marker::PhantomData }
    }

    /// Reassembles a memory from the parts returned by
    /// [`into_parts`](Self::into_parts).
    ///
    /// # Safety
    /// The first `len` slots of `slots` must be initialized.
    ///
    /// # Panics
    /// Panics if `len` exceeds the number of slots.
    pub unsafe fn from_parts(slots: S, len: usize) -> Self {
        assert!(len <= slots.slots().len(), "the length must fit the slots");
        Self { slots, len, _marker: std::marker::PhantomData }
    }

    /// Disassembles the memory without dropping its elements: the first
    /// `len` slots stay initialized and are owned by the caller now.
    pub fn into_parts(self) -> (S, usize) {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again.
        (unsafe { ptr::read(&this.slots) }, this.len)
    }

    /// Number of elements that fit.
    pub fn capacity(&self) -> usize {
        self.slots.slots().len()
    }

    /// The slots the elements are stored in.
    pub const fn slots(&self) -> &S {
        &self.slots
    }

    /// The slots the elements are stored in.
    ///
    /// # Safety
    /// The initialized elements must stay initialized.
    pub const unsafe fn slots_mut(&mut self) -> &mut S {
        &mut self.slots
    }

    /// The uninitialized slots after the elements, like
    /// `Vec::spare_capacity_mut`. Write them, then
    /// [`set_len`](Self::set_len) to count them as initialized.
    pub fn spare_capacity_mut(&mut self) -> &mut [MaybeUninit<T>] {
        &mut self.slots.slots_mut()[self.len..]
    }

    /// Sets the number of initialized elements, like `Vec::set_len`.
    ///
    /// # Safety
    /// `len` must not exceed [`capacity`](Self::capacity), and the first
    /// `len` slots must be initialized.
    pub const unsafe fn set_len(&mut self, len: usize) {
        self.len = len;
    }
}

impl<T> ArrayMem<T> {
    /// Allocates `capacity` slots on the heap.
    pub fn with_capacity(capacity: usize) -> Self {
        Self::new(Box::new_uninit_slice(capacity))
    }
}

impl<T, const N: usize> InlineMem<T, N> {
    /// Stores `N` slots inline.
    pub const fn new_inline() -> Self {
        Self::new([const { MaybeUninit::uninit() }; N])
    }
}

impl<T, S: Slots<T>> RawMem for ArrayMem<T, S> {
    type Item = T;

    fn allocated(&self) -> &[T] {
        // SAFETY: the first `len` slots are initialized.
        unsafe { &*(ptr::from_ref(&self.slots.slots()[..self.len]) as *const [T]) }
    }

    fn allocated_mut(&mut self) -> &mut [T] {
        let len = self.len;
        // SAFETY: the first `len` slots are initialized.
        unsafe { crate::uninit::assume_init_mut(&mut self.slots.slots_mut()[..len]) }
    }

    unsafe fn grow(
        &mut self,
        addition: usize,
        fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
    ) -> Result<&mut [T]> {
        let available = self.capacity() - self.len;
        let len = self.len.checked_add(addition).ok_or(CapacityOverflow)?;
        if len > self.capacity() {
            return Err(OverGrow { to_grow: addition, available });
        }
        // SAFETY: the first `len` slots are initialized, and the caller
        // initializes the tail with `fill`.
        Ok(unsafe { utils::fill_slots(self.slots.slots_mut(), &mut self.len, addition, 0, fill) })
    }

    fn shrink(&mut self, count: usize) -> Result<()> {
        let len = utils::shrunk_len(self.len, count);
        // SAFETY: the first `len` slots are initialized.
        unsafe { utils::truncate_slots(self.slots.slots_mut(), &mut self.len, len) };
        Ok(())
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.capacity())
    }
}

impl<T, S: Slots<T>> Drop for ArrayMem<T, S> {
    fn drop(&mut self) {
        // SAFETY: the first `len` slots are initialized.
        unsafe { utils::truncate_slots(self.slots.slots_mut(), &mut self.len, 0) };
    }
}

impl<T, S: Slots<T>> fmt::Debug for ArrayMem<T, S> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArrayMem")
            .field("len", &self.len)
            .field("capacity", &self.capacity())
            .finish()
    }
}

crate::impl_slice_access! {
    impl[T, S: Slots<T>] for ArrayMem<T, S> => T;
}
