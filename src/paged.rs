//! Stable virtual reservations on Unix and Windows. Access is bounded by
//! the requested limit, even when it falls in the middle of a page.
mod dynamic;
mod region;
pub use dynamic::DynamicMemory;

use crate::{Error, RawMem, RawPlace, Resizable, Result, capacity, resizable, utils};
use region::{Region, rounded};
use std::mem::MaybeUninit;

/// Typed contiguous memory with a fixed maximum element count. The base
/// address stays stable even when the accessible capacity shrinks to zero.
#[derive(Debug)]
#[doc(alias = "VirtualResizableDirectMemory")]
pub struct StableVirtualMem<T> {
    buf: RawPlace<T>,
    region: Region,
}

impl<T> StableVirtualMem<T> {
    /// Reserves addresses for at most `maximum` elements. Initially no pages
    /// are accessible. Use [reserve](Resizable::reserve) or grow on demand.
    pub fn new(maximum: usize) -> Result<Self> {
        const {
            assert!(align_of::<T>() <= capacity::MIN_PAGE_SIZE && size_of::<T>() > 0);
        }
        let region = Region::new(capacity::bytes_of::<T>(maximum)?)?;
        let mut buf = RawPlace::dangling();
        // SAFETY: the base is page-aligned and no bytes are accessible yet.
        unsafe {
            buf.set_buffer(region.base.cast(), 0);
        }
        Ok(Self { buf, region })
    }

    /// Maximum element capacity, excluding page padding.
    pub fn maximum(&self) -> usize {
        self.region.limit / size_of::<T>()
    }
}

impl<T> RawMem for StableVirtualMem<T> {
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
        // SAFETY: all required pages are committed and the caller initializes the tail.
        Ok(unsafe { self.buf.fill_tail(addition, 0, fill) })
    }
    fn shrink(&mut self, count: usize) -> Result<()> {
        self.buf.truncate(utils::shrunk_len(self.len(), count));
        Ok(())
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.maximum())
    }
}

impl<T> Resizable for StableVirtualMem<T> {
    fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    fn reserve(&mut self, additional: usize) -> Result<()> {
        self.reserve_exact(additional)
    }

    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        resizable::check_capacity(capacity, self.len())?;
        if capacity > self.maximum() {
            return Err(Error::CapacityOverflow);
        }
        let old = rounded(self.capacity() * size_of::<T>())?;
        let new = rounded(capacity * size_of::<T>())?;
        self.region.change(old.min(new)..old.max(new), new > old)?;
        // SAFETY: the entire new capacity is committed and includes every live element.
        unsafe {
            self.buf.set_buffer(self.region.base.cast(), capacity);
        }
        Ok(())
    }
}

impl<T> Drop for StableVirtualMem<T> {
    fn drop(&mut self) {
        self.buf.truncate(0);
    }
}

crate::impl_slice_access! { impl[T] for StableVirtualMem<T> => T; }

/// A fixed virtual byte range. Each access commits only the intersecting
/// pages. Data, including changes before a callback error, stays until drop.
#[derive(Debug)]
pub struct DemandPagedMemory(Region);

impl DemandPagedMemory {
    /// Reserves a positive byte limit at a stable address.
    pub fn new(capacity: usize) -> Result<Self> {
        Ok(Self(Region::new(capacity)?))
    }

    /// The exact addressable byte count.
    pub fn capacity(&self) -> usize {
        self.0.limit
    }

    /// Gives the callback exclusive access for the duration of the call.
    /// Newly committed bytes are zero. Empty ranges may start at the end.
    ///
    /// ```compile_fail
    /// let mut mem = platform_mem::DemandPagedMemory::new(1).unwrap();
    /// let escaped = mem.access(0, 1, |bytes| Ok(bytes)).unwrap();
    /// ```
    pub fn access<R>(
        &mut self,
        offset: usize,
        count: usize,
        f: impl FnOnce(&mut [u8]) -> Result<R>,
    ) -> Result<R> {
        let pages = self.0.pages(offset, count)?;
        self.0.change(pages, true)?;
        // SAFETY: the checked range is committed, zero-initialized or previously written.
        f(unsafe { self.0.bytes(offset..offset + count) })
    }
}
