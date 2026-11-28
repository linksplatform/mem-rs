//! Memory in anonymous virtual memory pages, mapped directly from the
//! system instead of the allocator.

use {
    crate::{RawMem, RawPlace, Resizable, Result, array_mem::Slots, capacity, resizable, utils},
    memmap2::{MmapMut, MmapOptions},
    std::{
        fmt::{self, Formatter},
        io,
        marker::PhantomData,
        mem::{self, MaybeUninit},
        ptr::{self, NonNull},
        slice,
    },
};

/// Maps `bytes` of fresh zeroed anonymous memory, aligned to a page.
pub fn map_anonymous(bytes: usize) -> io::Result<MmapMut> {
    let mmap = MmapOptions::new().len(bytes).map_anon()?;
    log::trace!("mapped {bytes} anonymous bytes at {:?}", mmap.as_ptr());
    Ok(mmap)
}

/// Growable memory in anonymous virtual memory pages, the
/// [`Resizable`] counterpart of C# `VirtualResizableDirectMemory`.
///
/// The capacity is always a whole number of pages, and growth at least
/// doubles it, so pushing elements one by one stays amortized O(1).
/// Shrinking keeps the capacity; [`shrink_to_fit`](Resizable::shrink_to_fit)
/// releases it.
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
pub struct VirtualMem<T> {
    buf: RawPlace<T>,
    mmap: Option<MmapMut>,
}

impl<T> VirtualMem<T> {
    /// An empty memory that maps nothing until it grows.
    pub const fn new() -> Self {
        Self { buf: RawPlace::dangling(), mmap: None }
    }

    /// An empty memory with room for at least `capacity` elements.
    pub fn with_capacity(capacity: usize) -> Result<Self> {
        let mut mem = Self::new();
        mem.remap(capacity)?;
        Ok(mem)
    }

    /// The pointer, length and capacity of the elements.
    pub const fn place(&self) -> &RawPlace<T> {
        &self.buf
    }

    /// The current mapping, if anything is mapped.
    pub const fn view(&self) -> Option<&MmapMut> {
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
        if capacity == 0 {
            self.mmap = None;
            // SAFETY: no element is left.
            unsafe { self.buf.set_buffer(NonNull::dangling(), 0) };
            return Ok(());
        }
        let mut mmap = map_anonymous(capacity::bytes_of::<T>(capacity)?)?;
        let ptr = NonNull::from(&mut mmap[..]).cast::<T>();
        // SAFETY: the new mapping is page-aligned, has room for `capacity`
        // elements and does not overlap the old one. The elements are moved,
        // and the old mapping is unmapped without dropping them.
        unsafe {
            ptr::copy_nonoverlapping(self.buf.as_non_null().as_ptr(), ptr.as_ptr(), self.buf.len());
            self.buf.set_buffer(ptr, capacity);
        }
        self.mmap = Some(mmap);
        Ok(())
    }
}

impl<T> Default for VirtualMem<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> RawMem for VirtualMem<T> {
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

impl<T> Resizable for VirtualMem<T> {
    fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        resizable::check_capacity(capacity, self.buf.len())?;
        self.remap(capacity)
    }
}

impl<T> Drop for VirtualMem<T> {
    fn drop(&mut self) {
        self.buf.truncate(0);
    }
}

impl<T> fmt::Debug for VirtualMem<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        utils::debug_mem(f, &self.buf, "VirtualMem")?.field("mmap", &self.mmap).finish()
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
pub struct VirtualSlots<T> {
    mmap: MmapMut,
    len: usize,
    _marker: PhantomData<T>,
}

impl<T> VirtualSlots<T> {
    /// Maps `len` slots.
    pub fn new(len: usize) -> Result<Self> {
        const {
            assert!(
                mem::align_of::<T>() <= capacity::MIN_PAGE_SIZE,
                "pages are not aligned enough for this type"
            );
        };
        let mmap = map_anonymous(capacity::bytes_of::<T>(len)?)?;
        Ok(Self { mmap, len, _marker: PhantomData })
    }

    /// The mapping that holds the slots.
    pub const fn view(&self) -> &MmapMut {
        &self.mmap
    }
}

// SAFETY: the mapping never moves or changes its length, and it is
// page-aligned with room for `len` elements.
unsafe impl<T> Slots<T> for VirtualSlots<T> {
    fn slots(&self) -> &[MaybeUninit<T>] {
        // SAFETY: see above; a zero-length mapping is still aligned.
        unsafe { slice::from_raw_parts(self.mmap.as_ptr().cast(), self.len) }
    }

    fn slots_mut(&mut self) -> &mut [MaybeUninit<T>] {
        // SAFETY: see above.
        unsafe { slice::from_raw_parts_mut(self.mmap.as_mut_ptr().cast(), self.len) }
    }
}

impl<T> fmt::Debug for VirtualSlots<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("VirtualSlots").field("mmap", &self.mmap).field("len", &self.len).finish()
    }
}

/// [`ArrayMem`](crate::ArrayMem) in anonymous virtual memory pages.
pub type VirtualArray<T> = crate::ArrayMem<T, VirtualSlots<T>>;

crate::impl_slice_access! {
    impl[T] for VirtualMem<T> => T;
}
