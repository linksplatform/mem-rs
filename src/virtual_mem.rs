//! Memory in anonymous virtual memory pages, mapped directly from the
//! system instead of the allocator.

use {
    crate::{
        RawMem, RawPlace, Resizable, Result,
        array_mem::Slots,
        capacity,
        map::{DefaultMapper, Mapper, View},
        resizable, utils,
    },
    std::{
        fmt::{self, Formatter},
        io,
        marker::PhantomData,
        mem::{self, MaybeUninit},
        ptr::{self, NonNull},
        slice,
    },
};

/// Maps `bytes` of fresh zeroed anonymous memory with `M`, aligned to a
/// page, or nothing for zero bytes.
pub fn map_anonymous<M: Mapper>(bytes: usize) -> io::Result<Option<M::View>> {
    if bytes == 0 {
        return Ok(None);
    }
    let view = M::map_anon(bytes);
    match &view {
        Ok(view) => log::trace!("mapped {bytes} anonymous bytes by {} at {view:?}", M::NAME),
        Err(error) => log::warn!("failed to map {bytes} anonymous bytes by {}: {error}", M::NAME),
    }
    view.map(Some)
}

/// The start of `view` as `T`, or a dangling pointer aligned for `T` without
/// a view.
pub fn view_ptr<T, V: View>(view: Option<&mut V>) -> NonNull<T> {
    view.and_then(|view| NonNull::new(view.as_mut_ptr().cast())).unwrap_or(NonNull::dangling())
}

/// Growable memory in anonymous virtual memory pages, the
/// [`Resizable`] counterpart of C# `VirtualResizableDirectMemory`.
///
/// The capacity is always a whole number of pages, and growth at least
/// doubles it, so pushing elements one by one stays amortized O(1).
/// Shrinking keeps the capacity; [`shrink_to_fit`](Resizable::shrink_to_fit)
/// releases it. `M` chooses the [`Mapper`] backend.
///
/// ```
/// use platform_mem::{RawMem, Resizable, VirtualMem};
///
/// let mut mem = VirtualMem::<u64>::new();
/// mem.grow_filled(3, 7)?;
/// assert_eq!(mem[..], [7, 7, 7]);
/// assert!(mem.capacity() >= 512); // a whole page at least
/// # Ok::<_, platform_mem::Error>(())
/// ```
#[doc(alias = "VirtualResizableDirectMemory")]
#[doc(alias = "AnonymousMem")]
pub struct VirtualMem<T, M: Mapper = DefaultMapper> {
    buf: RawPlace<T>,
    mmap: Option<M::View>,
}

impl<T> VirtualMem<T> {
    /// An empty memory mapped by the [`DefaultMapper`], which maps nothing
    /// until it grows.
    pub const fn new() -> Self {
        Self::with_mapper()
    }
}

impl<T, M: Mapper> VirtualMem<T, M> {
    /// An empty memory mapped by `M`, which maps nothing until it grows.
    pub const fn with_mapper() -> Self {
        Self { buf: RawPlace::dangling(), mmap: None }
    }

    /// An empty memory with room for at least `capacity` elements.
    pub fn with_capacity(capacity: usize) -> Result<Self> {
        let mut mem = Self::with_mapper();
        mem.remap(capacity)?;
        Ok(mem)
    }

    /// The pointer, length and capacity of the elements.
    pub const fn place(&self) -> &RawPlace<T> {
        &self.buf
    }

    /// The current mapping, if anything is mapped.
    pub const fn view(&self) -> Option<&M::View> {
        self.mmap.as_ref()
    }

    /// Moves the elements to a new mapping with room for at least
    /// `capacity` elements, rounded up to whole pages, dropping the
    /// elements that do not fit. A zero capacity unmaps everything.
    ///
    /// On error the previous mapping and elements are kept.
    pub fn remap(&mut self, capacity: usize) -> Result<()> {
        const {
            assert!(
                mem::align_of::<T>() <= capacity::MIN_PAGE_SIZE,
                "pages are not aligned enough for this type"
            );
        };
        self.buf.truncate(capacity);
        let capacity = capacity::page_elements::<T>(capacity)?;
        if capacity == self.buf.capacity() {
            return Ok(());
        }
        log::trace!("remapping {} -> {capacity} elements", self.buf.capacity());
        let mut mmap = map_anonymous::<M>(capacity::bytes_of::<T>(capacity)?)?;
        let ptr = view_ptr::<T, _>(mmap.as_mut());
        // SAFETY: the new mapping is page-aligned, has room for `capacity`
        // elements and does not overlap the old one. The elements are moved,
        // and the old mapping is unmapped without dropping them. Without a
        // mapping the capacity and the length are zero.
        unsafe {
            ptr::copy_nonoverlapping(self.buf.as_non_null().as_ptr(), ptr.as_ptr(), self.buf.len());
            self.buf.set_buffer(ptr, capacity);
        }
        self.mmap = mmap;
        Ok(())
    }
}

impl<T> Default for VirtualMem<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, M: Mapper> RawMem for VirtualMem<T, M> {
    type Item = T;

    fn allocated(&self) -> &[T] {
        self.buf.as_slice()
    }

    fn allocated_mut(&mut self) -> &mut [T] {
        self.buf.as_slice_mut()
    }

    unsafe fn grow(
        &mut self,
        addition: usize,
        fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
    ) -> Result<&mut [T]> {
        self.reserve(addition)?;
        // SAFETY: the capacity was reserved above, and the caller
        // initializes the tail with `fill`.
        Ok(unsafe { self.buf.fill_tail(addition, 0, fill) })
    }

    fn shrink(&mut self, count: usize) -> Result<()> {
        self.buf.truncate(utils::shrunk_len(self.buf.len(), count));
        Ok(())
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.buf.capacity())
    }
}

impl<T, M: Mapper> Resizable for VirtualMem<T, M> {
    fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        resizable::check_capacity(capacity, self.buf.len())?;
        self.remap(capacity)
    }
}

impl<T, M: Mapper> Drop for VirtualMem<T, M> {
    fn drop(&mut self) {
        self.buf.truncate(0);
    }
}

impl<T, M: Mapper> fmt::Debug for VirtualMem<T, M> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        utils::debug_mem(f, &self.buf, "VirtualMem")?
            .field("mapper", &M::NAME)
            .field("mmap", &self.mmap)
            .finish()
    }
}

/// A fixed number of [`Slots`] in anonymous virtual memory pages, for an
/// [`ArrayMem`](crate::ArrayMem) that does not use the allocator.
///
/// ```
/// use platform_mem::{RawMem, VirtualArray, VirtualSlots};
///
/// let mut mem = VirtualArray::new(VirtualSlots::<u32>::new(1000)?);
/// mem.grow_filled(1000, 1)?;
/// assert_eq!(mem.iter().sum::<u32>(), 1000);
/// # Ok::<_, platform_mem::Error>(())
/// ```
pub struct VirtualSlots<T, M: Mapper = DefaultMapper> {
    mmap: Option<M::View>,
    len: usize,
    _marker: PhantomData<T>,
}

impl<T> VirtualSlots<T> {
    /// Maps `len` slots with the [`DefaultMapper`].
    pub fn new(len: usize) -> Result<Self> {
        Self::with_mapper(len)
    }
}

impl<T, M: Mapper> VirtualSlots<T, M> {
    /// Maps `len` slots with `M`.
    pub fn with_mapper(len: usize) -> Result<Self> {
        const {
            assert!(
                mem::align_of::<T>() <= capacity::MIN_PAGE_SIZE,
                "pages are not aligned enough for this type"
            );
        };
        let mmap = map_anonymous::<M>(capacity::bytes_of::<T>(len)?)?;
        Ok(Self { mmap, len, _marker: PhantomData })
    }

    /// The mapping that holds the slots, if there is any slot.
    pub const fn view(&self) -> Option<&M::View> {
        self.mmap.as_ref()
    }
}

// SAFETY: the mapping never moves or changes its length, and it is
// page-aligned with room for `len` elements. Without a mapping, `len` is
// zero and the dangling pointer is aligned for any page-aligned `T`.
unsafe impl<T, M: Mapper> Slots<T> for VirtualSlots<T, M> {
    fn slots(&self) -> &[MaybeUninit<T>] {
        let ptr = self
            .mmap
            .as_ref()
            .map_or(NonNull::<T>::dangling().as_ptr().cast_const().cast(), View::as_ptr);
        // SAFETY: see above.
        unsafe { slice::from_raw_parts(ptr.cast(), self.len) }
    }

    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>] {
        let ptr = view_ptr::<MaybeUninit<T>, _>(self.mmap.as_mut());
        // SAFETY: see above.
        unsafe { slice::from_raw_parts_mut(ptr.as_ptr(), self.len) }
    }
}

impl<T, M: Mapper> fmt::Debug for VirtualSlots<T, M> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("VirtualSlots")
            .field("mapper", &M::NAME)
            .field("mmap", &self.mmap)
            .field("len", &self.len)
            .finish()
    }
}

/// [`ArrayMem`](crate::ArrayMem) in anonymous virtual memory pages.
pub type VirtualArray<T, M = DefaultMapper> = crate::ArrayMem<T, VirtualSlots<T, M>>;

crate::impl_slice_access! {
    impl[T, M: Mapper] for VirtualMem<T, M> => T;
}
