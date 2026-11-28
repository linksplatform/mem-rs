use {
    crate::{
        Error::{AllocError, CapacityOverflow},
        RawMem, RawPlace, Resizable, Result, resizable, utils,
    },
    allocator_api2::alloc::Allocator,
    std::{
        alloc::Layout,
        fmt::{self, Debug, Formatter},
        mem::MaybeUninit,
        ptr::NonNull,
    },
};

/// Allocator-backed memory storage.
///
/// Wraps any [`Allocator`] to provide a [`RawMem`] implementation.
/// [`grow`](RawMem::grow) allocates exactly the requested capacity unless
/// enough was [reserved](Resizable::reserve) before.
/// Memory is freed and elements are dropped when the `Alloc` is dropped.
pub struct Alloc<T, A: Allocator> {
    buf: RawPlace<T>,
    alloc: A,
}

impl<T, A: Allocator> Alloc<T, A> {
    /// Construct a new empty `Alloc<T, A>`.
    /// It will not allocate until [growing][RawMem::grow].
    /// ```
    /// # use platform_mem::Global;
    /// // It's able to be static
    /// static ALLOC: Global<()> = Global::new();
    /// ```
    pub const fn new(alloc: A) -> Self {
        Self { buf: RawPlace::dangling(), alloc }
    }

    /// The allocator used for this memory.
    pub const fn allocator(&self) -> &A {
        &self.alloc
    }

    /// The pointer, length and capacity of the buffer.
    pub const fn place(&self) -> &RawPlace<T> {
        &self.buf
    }

    /// Changes the allocation to hold exactly `capacity` elements, dropping
    /// the elements that do not fit. A zero capacity frees the allocation.
    ///
    /// If the allocator fails, the previous allocation is kept, so the
    /// layout used to free it later still matches the one it was allocated
    /// with.
    pub fn reallocate(&mut self, capacity: usize) -> Result<()> {
        self.buf.truncate(capacity);
        if capacity == self.buf.capacity() {
            return Ok(());
        }
        let layout = Layout::array::<T>(capacity).map_err(|_| CapacityOverflow)?;
        log::trace!("reallocating {} -> {capacity} elements of {layout:?}", self.buf.capacity());

        let ptr = match self.buf.current_memory() {
            None => self.alloc.allocate(layout),
            Some((ptr, old_layout)) if capacity == 0 => {
                // SAFETY: `ptr` was allocated by `self.alloc` with
                // `old_layout`, and no element is left in it.
                unsafe {
                    self.alloc.deallocate(ptr, old_layout);
                    self.buf.set_buffer(NonNull::dangling(), 0);
                }
                return Ok(());
            }
            // SAFETY: `ptr` was allocated by `self.alloc` with `old_layout`,
            // and the new layout is larger or smaller as required.
            Some((ptr, old_layout)) if layout.size() > old_layout.size() => unsafe {
                self.alloc.grow(ptr, old_layout, layout)
            },
            Some((ptr, old_layout)) => unsafe { self.alloc.shrink(ptr, old_layout, layout) },
        }
        .map_err(|_| {
            log::warn!("failed to allocate {layout:?}");
            AllocError { layout, non_exhaustive: () }
        })?;

        // SAFETY: the new allocation holds `capacity` elements, at least the
        // initialized ones, which the allocator moved if needed.
        unsafe { self.buf.set_buffer(ptr.cast(), capacity) };
        Ok(())
    }
}

impl<T, A: Allocator> RawMem for Alloc<T, A> {
    type Item = T;

    fn allocated(&self) -> &[Self::Item] {
        self.buf.as_slice()
    }

    fn allocated_mut(&mut self) -> &mut [Self::Item] {
        self.buf.as_slice_mut()
    }

    unsafe fn grow(
        &mut self,
        addition: usize,
        fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
    ) -> Result<&mut [T]> {
        self.reserve_exact(addition)?;
        // SAFETY: the capacity was reserved above, allocators always provide
        // uninitialized memory, and the caller initializes it with `fill`.
        Ok(unsafe { self.buf.fill_tail(addition, 0, fill) })
    }

    fn shrink(&mut self, count: usize) -> Result<()> {
        let len = utils::shrunk_len(self.buf.len(), count);
        self.reallocate(len)
    }
}

impl<T, A: Allocator> Resizable for Alloc<T, A> {
    fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        resizable::check_capacity(capacity, self.buf.len())?;
        self.reallocate(capacity)
    }
}

impl<T, A: Allocator> Drop for Alloc<T, A> {
    fn drop(&mut self) {
        self.buf.truncate(0);
        if let Some((ptr, layout)) = self.buf.current_memory() {
            // SAFETY: `ptr` was allocated by `self.alloc` with `layout`.
            unsafe { self.alloc.deallocate(ptr, layout) };
        }
    }
}

impl<T, A: Allocator + Debug> Debug for Alloc<T, A> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        utils::debug_mem(f, &self.buf, "Alloc")?.field("alloc", &self.alloc).finish()
    }
}
