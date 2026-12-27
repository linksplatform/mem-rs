//! A single, exclusively owned virtual address range. Only whole pages change state.
use crate::{Error::CapacityOverflow, Result, capacity};
use std::{io, ops::Range, ptr::NonNull};

#[derive(Debug)]
pub(super) struct Region {
    pub(super) base: NonNull<u8>,
    pub(super) limit: usize,
    size: usize,
}

// SAFETY: the reservation is process-wide and owned exclusively. Access to
// bytes and page transitions require a mutable borrow of the owner.
unsafe impl Send for Region {}
unsafe impl Sync for Region {}

pub(super) fn rounded(bytes: usize) -> Result<usize> {
    capacity::round_up(bytes, capacity::page_size())
        .filter(|&len| isize::try_from(len).is_ok())
        .ok_or(CapacityOverflow)
}

impl Region {
    pub(super) fn new(limit: usize) -> Result<Self> {
        if limit == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty reservation").into());
        }
        let size = rounded(limit)?;
        let base = sys::reserve(size)?;
        log::trace!("reserved {size} bytes at {base:?}");
        Ok(Self { base, limit, size })
    }

    pub(super) fn pages(&self, offset: usize, count: usize) -> Result<Range<usize>> {
        let end = offset.checked_add(count).ok_or(CapacityOverflow)?;
        if end > self.limit {
            return Err(crate::Error::OutOfBounds {
                index: offset.max(self.limit),
                len: self.limit,
            });
        }
        let page = capacity::page_size();
        let start = offset - offset % page;
        Ok(start..if count == 0 { start } else { rounded(end)? })
    }

    pub(super) fn change(&mut self, pages: Range<usize>, commit: bool) -> io::Result<()> {
        if pages.is_empty() {
            return Ok(());
        }
        let page = capacity::page_size();
        assert!(
            pages.end <= self.size
                && pages.start.is_multiple_of(page)
                && pages.end.is_multiple_of(page)
        );
        // SAFETY: page-aligned subset of our live reservation. The caller
        // ensures no borrows of the affected range survive a decommit.
        unsafe {
            sys::change(self.base.as_ptr().add(pages.start), pages.len(), commit)?;
        }
        log::trace!("changed pages {pages:?} at {:?}, commit={commit}", self.base);
        Ok(())
    }

    /// The entire range must be committed, initialized bytes.
    pub(super) unsafe fn bytes(&mut self, range: Range<usize>) -> &mut [u8] {
        // SAFETY: guaranteed by the caller, with exclusive access to this region.
        unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr().add(range.start), range.len()) }
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: no outstanding slices or other owners remain.
        if let Err(error) = unsafe { sys::release(self.base.as_ptr(), self.size) } {
            log::error!("failed to release reservation: {error}");
        }
    }
}

#[cfg(unix)]
mod sys {
    use super::{NonNull, io};

    pub(super) fn reserve(size: usize) -> io::Result<NonNull<u8>> {
        // SAFETY: the OS selects an unused range. No file is involved.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        NonNull::new(ptr.cast()).ok_or_else(|| {
            // SAFETY: a successful mapping at zero cannot back Rust references.
            unsafe {
                libc::munmap(ptr, size);
            }
            io::Error::other("mmap returned null")
        })
    }

    pub(super) unsafe fn change(ptr: *mut u8, size: usize, commit: bool) -> io::Result<()> {
        // SAFETY: the range is page aligned and exclusively reserved by us.
        // Replacing just these pages discards their contents on every Unix,
        // even where MADV_DONTNEED does not guarantee zeroes on reuse.
        let failed = unsafe {
            if commit {
                libc::mprotect(ptr.cast(), size, libc::PROT_READ | libc::PROT_WRITE) != 0
            } else {
                libc::mmap(
                    ptr.cast(),
                    size,
                    libc::PROT_NONE,
                    libc::MAP_FIXED | libc::MAP_PRIVATE | libc::MAP_ANON,
                    -1,
                    0,
                ) == libc::MAP_FAILED
            }
        };
        if failed { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    pub(super) unsafe fn release(ptr: *mut u8, size: usize) -> io::Result<()> {
        // SAFETY: the caller owns the entire reservation.
        if unsafe { libc::munmap(ptr.cast(), size) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::{NonNull, io};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE,
        VirtualAlloc, VirtualFree,
    };

    pub(super) fn reserve(size: usize) -> io::Result<NonNull<u8>> {
        // SAFETY: reserve a new range at an OS-selected address.
        NonNull::new(
            unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_NOACCESS) }.cast(),
        )
        .ok_or_else(io::Error::last_os_error)
    }

    pub(super) unsafe fn change(ptr: *mut u8, size: usize, commit: bool) -> io::Result<()> {
        // SAFETY: the caller owns this page-aligned range. Recommitting an
        // already committed page preserves its data.
        let failed = unsafe {
            if commit {
                VirtualAlloc(ptr.cast(), size, MEM_COMMIT, PAGE_READWRITE).is_null()
            } else {
                VirtualFree(ptr.cast(), size, MEM_DECOMMIT) == 0
            }
        };
        if failed { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    pub(super) unsafe fn release(ptr: *mut u8, _size: usize) -> io::Result<()> {
        // SAFETY: release the original base with a zero size, as required by MEM_RELEASE.
        if unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    use super::{NonNull, io};
    pub(super) fn reserve(_: usize) -> io::Result<NonNull<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub(super) unsafe fn change(_: *mut u8, _: usize, _: bool) -> io::Result<()> {
        unreachable!()
    }
    pub(super) unsafe fn release(_: *mut u8, _: usize) -> io::Result<()> {
        unreachable!()
    }
}
