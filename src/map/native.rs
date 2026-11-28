//! The dependency-free [`Native`] mapper: `mmap` on Unix and
//! `CreateFileMappingW` on Windows.

use {
    super::{Mapper, View, check_len},
    std::{fmt, fs::File, io, ptr::NonNull},
};

/// Maps memory with the system calls directly: `mmap`, `msync` and `munmap`
/// on Unix, `CreateFileMappingW`, `MapViewOfFile`, `FlushViewOfFile` and
/// `UnmapViewOfFile` on Windows. Other systems report
/// [`Unsupported`](io::ErrorKind::Unsupported).
///
/// On Windows it maps a file with its new size, which extends the file even
/// while older views of it exist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Native;

/// A view created by [`Native`].
pub struct NativeView {
    ptr: NonNull<u8>,
    len: usize,
}

// SAFETY: the view owns its mapping like a `Box<[u8]>`, and the system calls
// on it may run from any thread.
unsafe impl Send for NativeView {}
// SAFETY: `&NativeView` only reads the pointer or asks the system to flush.
unsafe impl Sync for NativeView {}

impl fmt::Debug for NativeView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeView").field("ptr", &self.ptr).field("len", &self.len).finish()
    }
}

// SAFETY: the system maps whole pages, which stay in place until `drop`.
unsafe impl View for NativeView {
    fn as_ptr(&self) -> *const u8 {
        self.ptr.as_ptr()
    }

    fn as_mut_ptr(&mut self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    fn len(&self) -> usize {
        self.len
    }

    fn flush_range(&self, offset: usize, len: usize) -> io::Result<()> {
        sys::flush(self, offset, len, false)
    }

    fn flush_range_async(&self, offset: usize, len: usize) -> io::Result<()> {
        sys::flush(self, offset, len, true)
    }
}

impl Drop for NativeView {
    fn drop(&mut self) {
        if let Err(error) = sys::unmap(self) {
            log::error!("failed to unmap {self:?}: {error}");
        }
    }
}

impl Mapper for Native {
    type View = NativeView;

    const NAME: &'static str = "native";
    const EXTENDS_FILE: bool = cfg!(windows);

    unsafe fn map_file(file: &File, len: usize) -> io::Result<NativeView> {
        check_len(len)?;
        sys::map(Some(file), len)
    }

    fn map_anon(len: usize) -> io::Result<NativeView> {
        check_len(len)?;
        sys::map(None, len)
    }
}

#[cfg(unix)]
mod sys {
    use {
        super::NativeView,
        std::{fs::File, io, os::fd::AsRawFd, ptr::NonNull},
    };

    pub fn map(file: Option<&File>, len: usize) -> io::Result<NativeView> {
        let (flags, fd) = file.map_or((libc::MAP_PRIVATE | libc::MAP_ANON, -1), |file| {
            (libc::MAP_SHARED, file.as_raw_fd())
        });
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        // SAFETY: a fresh mapping at an address chosen by the system cannot
        // overlap any Rust object.
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, prot, flags, fd, 0) };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(ptr.cast()).ok_or_else(|| io::Error::other("mmap returned null"))?;
        Ok(NativeView { ptr, len })
    }

    pub fn flush(view: &NativeView, offset: usize, len: usize, nowait: bool) -> io::Result<()> {
        let range = crate::map::page_range(offset, len, view.len)?;
        if len == 0 {
            return Ok(());
        }
        let flags = if nowait { libc::MS_ASYNC } else { libc::MS_SYNC };
        // SAFETY: the range starts at a page inside the mapping.
        let ptr = unsafe { view.ptr.as_ptr().add(range.start) };
        // SAFETY: `msync` only reads the range, which lies inside the mapping.
        if unsafe { libc::msync(ptr.cast(), range.len(), flags) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn unmap(view: &NativeView) -> io::Result<()> {
        // SAFETY: the view owns the mapping, and nothing uses it after drop.
        if unsafe { libc::munmap(view.ptr.as_ptr().cast(), view.len) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
mod sys {
    use {
        super::NativeView,
        std::{fs::File, io, os::windows::io::AsRawHandle, ptr::NonNull},
        windows_sys::Win32::{
            Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
            System::Memory::{
                CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, FlushViewOfFile,
                MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
            },
        },
    };

    pub fn map(file: Option<&File>, len: usize) -> io::Result<NativeView> {
        let handle = file.map_or(INVALID_HANDLE_VALUE, |file| file.as_raw_handle().cast());
        let size = len as u64;
        // SAFETY: the handle is an open file or `INVALID_HANDLE_VALUE`, which
        // asks for memory backed by the paging file. A size larger than the
        // file extends it.
        let mapping = unsafe {
            CreateFileMappingW(
                handle,
                std::ptr::null(),
                PAGE_READWRITE,
                (size >> 32) as u32,
                size as u32,
                std::ptr::null(),
            )
        };
        if mapping.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the mapping object is valid and at least `len` bytes long.
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, len) };
        let result = NonNull::new(view.Value.cast()).ok_or_else(io::Error::last_os_error);
        // SAFETY: the view keeps the mapping object alive without its handle.
        unsafe { CloseHandle(mapping) };
        Ok(NativeView { ptr: result?, len })
    }

    pub fn flush(view: &NativeView, offset: usize, len: usize, _nowait: bool) -> io::Result<()> {
        crate::map::page_range(offset, len, view.len)?;
        if len == 0 {
            return Ok(());
        }
        // `FlushViewOfFile` starts the writes without waiting for the disk;
        // `File::sync_all` waits for them.
        // SAFETY: the range lies inside the view.
        let ptr = unsafe { view.ptr.as_ptr().add(offset) };
        // SAFETY: see above.
        if unsafe { FlushViewOfFile(ptr.cast(), len) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn unmap(view: &NativeView) -> io::Result<()> {
        let address = MEMORY_MAPPED_VIEW_ADDRESS { Value: view.ptr.as_ptr().cast() };
        // SAFETY: the view owns the mapping, and nothing uses it after drop.
        if unsafe { UnmapViewOfFile(address) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    use {super::NativeView, std::fs::File, std::io};

    fn unsupported() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "no native memory maps on this system")
    }

    pub fn map(_: Option<&File>, _: usize) -> io::Result<NativeView> {
        Err(unsupported())
    }

    pub fn flush(_: &NativeView, _: usize, _: usize, _: bool) -> io::Result<()> {
        Err(unsupported())
    }

    pub fn unmap(_: &NativeView) -> io::Result<()> {
        Err(unsupported())
    }
}
