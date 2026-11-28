//! Interchangeable memory-map backends.
//!
//! [`FileMapped`](crate::FileMapped), [`TempFile`](crate::TempFile),
//! [`VirtualMem`](crate::VirtualMem) and [`VirtualSlots`](crate::VirtualSlots)
//! take a [`Mapper`] type parameter that creates their views, so the same
//! code runs on any of these backends:
//!
//! | Mapper | Dependency | Cargo feature |
//! |--------|------------|---------------|
//! | `Memmap2` | [`memmap2`](https://crates.io/crates/memmap2) | `memmap2` (default) |
//! | `MmapRs` | [`mmap-rs`](https://crates.io/crates/mmap-rs) | `mmap-rs` |
//! | [`Native`] | none: `libc` on Unix, `windows-sys` on Windows | always available |
//!
//! [`DefaultMapper`] is the first available of `Memmap2`, `MmapRs` and
//! `Native`, so turning off default features (`default-features = false`)
//! leaves a crate without any mmap dependency.
//!
//! ```
//! use platform_mem::{FileMapped, RawMem, map::Native};
//!
//! let mut mem = FileMapped::<u64, Native>::with_mapper(tempfile::tempfile()?)?;
//! mem.grow_filled(3, 7)?;
//! assert_eq!(mem[..], [7, 7, 7]);
//! # Ok::<_, Box<dyn std::error::Error>>(())
//! ```
//!
//! Implement [`Mapper`] and [`View`] to plug in another backend.

mod native;

pub use native::{Native, NativeView};

use std::{fmt, fs::File, io, ops::Range};

/// A writable mapping of memory, which unmaps itself when dropped.
///
/// # Safety
/// [`as_ptr`](Self::as_ptr) and [`as_mut_ptr`](Self::as_mut_ptr) must point
/// to [`len`](Self::len) bytes that are readable, writable, aligned to a
/// page, and stay at the same address until the view is dropped, even when
/// the view itself is moved.
pub unsafe trait View: Send + Sync + fmt::Debug {
    /// The first mapped byte.
    fn as_ptr(&self) -> *const u8;

    /// The first mapped byte, for writing.
    fn as_mut_ptr(&mut self) -> *mut u8;

    /// The number of mapped bytes.
    fn len(&self) -> usize;

    /// Whether nothing is mapped.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The mapped bytes.
    fn as_slice(&self) -> &[u8] {
        // SAFETY: the trait guarantees `len` readable bytes.
        unsafe { std::slice::from_raw_parts(self.as_ptr(), self.len()) }
    }

    /// The mapped bytes, for writing.
    fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: the trait guarantees `len` writable bytes.
        unsafe { std::slice::from_raw_parts_mut(self.as_mut_ptr(), self.len()) }
    }

    /// Writes the modified bytes in `offset..offset + len` back to the
    /// mapped file and waits until the write completes. Anonymous views
    /// have nothing to write.
    fn flush_range(&self, offset: usize, len: usize) -> io::Result<()>;

    /// Starts writing the modified bytes in `offset..offset + len` back to
    /// the mapped file without waiting.
    fn flush_range_async(&self, offset: usize, len: usize) -> io::Result<()>;

    /// [`flush_range`](Self::flush_range) of the whole view.
    fn flush(&self) -> io::Result<()> {
        self.flush_range(0, self.len())
    }

    /// [`flush_range_async`](Self::flush_range_async) of the whole view.
    fn flush_async(&self) -> io::Result<()> {
        self.flush_range_async(0, self.len())
    }
}

/// Creates [`View`]s of files and of anonymous memory.
///
/// Mappers are zero-sized markers used as type parameters, such as
/// `FileMapped<T, Native>`.
pub trait Mapper: 'static {
    /// The mapping this backend creates.
    type View: View;

    /// The name shown in logs.
    const NAME: &'static str;

    /// Whether [`map_file`](Self::map_file) extends a shorter file to `len`
    /// bytes, even while other views of the file exist. On Windows such a
    /// mapper lets [`FileMapped`](crate::FileMapped) grow by mapping the
    /// larger view before releasing the old one, instead of unmapping first
    /// to resize the file.
    const EXTENDS_FILE: bool = false;

    /// Maps the first `len` bytes of `file` for reading and writing,
    /// sharing writes with the file. `len` must not be zero.
    ///
    /// # Safety
    /// Unless [`EXTENDS_FILE`](Self::EXTENDS_FILE) holds, the file must be at
    /// least `len` bytes long. While the view exists, the file must not be
    /// shortened below `len` bytes, and the mapped bytes must not be changed
    /// by other means in a way that breaks invariants of the values stored
    /// in them.
    unsafe fn map_file(file: &File, len: usize) -> io::Result<Self::View>;

    /// Maps `len` bytes of fresh zeroed memory that belongs to no file.
    /// `len` must not be zero.
    fn map_anon(len: usize) -> io::Result<Self::View>;
}

/// The mapper used when none is named: the first enabled of [`Memmap2`],
/// `MmapRs` and [`Native`].
#[cfg(feature = "memmap2")]
pub type DefaultMapper = Memmap2;

/// The mapper used when none is named: the first enabled of `Memmap2`,
/// [`MmapRs`] and [`Native`].
#[cfg(all(not(feature = "memmap2"), feature = "mmap-rs"))]
pub type DefaultMapper = MmapRs;

/// The mapper used when none is named: the first enabled of `Memmap2`,
/// `MmapRs` and [`Native`].
#[cfg(not(any(feature = "memmap2", feature = "mmap-rs")))]
pub type DefaultMapper = Native;

/// Rejects empty views, which no system can map.
pub fn check_len(len: usize) -> io::Result<()> {
    if len == 0 {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "cannot map zero bytes"))
    } else {
        Ok(())
    }
}

/// Checks that `offset..offset + len` lies inside a view of `view_len`
/// bytes, and widens it down to the start of its first page, as `msync`
/// requires.
pub fn page_range(offset: usize, len: usize, view_len: usize) -> io::Result<Range<usize>> {
    let end = offset.checked_add(len).filter(|&end| end <= view_len).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("cannot flush {len} bytes at {offset} of a {view_len} byte view"),
        )
    })?;
    let start = offset - offset % crate::capacity::page_size();
    Ok(start..end)
}

/// The [`memmap2`](https://crates.io/crates/memmap2) backend, enabled by the
/// default `memmap2` feature.
#[cfg(feature = "memmap2")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Memmap2;

#[cfg(feature = "memmap2")]
impl Mapper for Memmap2 {
    type View = memmap2::MmapMut;

    const NAME: &'static str = "memmap2";

    unsafe fn map_file(file: &File, len: usize) -> io::Result<Self::View> {
        check_len(len)?;
        // SAFETY: the caller upholds the contract of `Mapper::map_file`.
        unsafe { memmap2::MmapOptions::new().len(len).map_mut(file) }
    }

    fn map_anon(len: usize) -> io::Result<Self::View> {
        check_len(len)?;
        memmap2::MmapOptions::new().len(len).map_anon()
    }
}

// SAFETY: `memmap2` maps page-aligned memory that stays in place until drop.
#[cfg(feature = "memmap2")]
unsafe impl View for memmap2::MmapMut {
    fn as_ptr(&self) -> *const u8 {
        <[u8]>::as_ptr(self)
    }

    fn as_mut_ptr(&mut self) -> *mut u8 {
        <[u8]>::as_mut_ptr(self)
    }

    fn len(&self) -> usize {
        <[u8]>::len(self)
    }

    fn flush_range(&self, offset: usize, len: usize) -> io::Result<()> {
        page_range(offset, len, View::len(self))?;
        // On Windows `FlushViewOfFile` flushes to the end of the view for a
        // zero length, which fails at the end of the view.
        if len == 0 {
            return Ok(());
        }
        Self::flush_range(self, offset, len)
    }

    fn flush_range_async(&self, offset: usize, len: usize) -> io::Result<()> {
        page_range(offset, len, View::len(self))?;
        if len == 0 {
            return Ok(());
        }
        Self::flush_async_range(self, offset, len)
    }
}

/// The [`mmap-rs`](https://crates.io/crates/mmap-rs) backend, enabled by the
/// `mmap-rs` feature. On Windows it extends files while they are mapped.
#[cfg(feature = "mmap-rs")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct MmapRs;

#[cfg(feature = "mmap-rs")]
impl MmapRs {
    fn io_error(error: mmap_rs::Error) -> io::Error {
        match error {
            mmap_rs::Error::Io(error) => error,
            error => io::Error::other(error),
        }
    }
}

#[cfg(feature = "mmap-rs")]
impl Mapper for MmapRs {
    type View = mmap_rs::MmapMut;

    const NAME: &'static str = "mmap-rs";
    // `CreateFileMappingW` with an explicit size extends the file.
    const EXTENDS_FILE: bool = cfg!(windows);

    unsafe fn map_file(file: &File, len: usize) -> io::Result<Self::View> {
        check_len(len)?;
        let options = mmap_rs::MmapOptions::new(len).map_err(Self::io_error)?;
        // SAFETY: the caller upholds the contract of `Mapper::map_file`.
        // `SHARED` writes to the file instead of a private copy.
        unsafe { options.with_file(file, 0) }
            .with_flags(mmap_rs::MmapFlags::SHARED)
            .map_mut()
            .map_err(Self::io_error)
    }

    fn map_anon(len: usize) -> io::Result<Self::View> {
        check_len(len)?;
        mmap_rs::MmapOptions::new(len)
            .and_then(mmap_rs::MmapOptions::map_mut)
            .map_err(Self::io_error)
    }
}

// SAFETY: `mmap-rs` maps page-aligned memory that stays in place until drop.
#[cfg(feature = "mmap-rs")]
unsafe impl View for mmap_rs::MmapMut {
    fn as_ptr(&self) -> *const u8 {
        Self::as_ptr(self)
    }

    fn as_mut_ptr(&mut self) -> *mut u8 {
        Self::as_mut_ptr(self)
    }

    fn len(&self) -> usize {
        self.size()
    }

    fn flush_range(&self, offset: usize, len: usize) -> io::Result<()> {
        // `mmap-rs` passes the range to `msync`, which needs a page start.
        let range = page_range(offset, len, self.size())?;
        if len == 0 {
            return Ok(());
        }
        self.flush(range).map_err(MmapRs::io_error)
    }

    fn flush_range_async(&self, offset: usize, len: usize) -> io::Result<()> {
        let range = page_range(offset, len, self.size())?;
        if len == 0 {
            return Ok(());
        }
        self.flush_async(range).map_err(MmapRs::io_error)
    }
}
