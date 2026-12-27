//! [`FileArray`]: elements stored in a file and accessed with positional
//! reads and writes instead of a mapping, like C# `FileArrayMemory`.
//!
//! Use it when mapping is undesirable: files on network shares, files
//! larger than the address space, or many small random accesses that should
//! not keep pages resident. The positional I/O helpers ([`read_at`],
//! [`write_at`], [`read_exact_at`], [`write_all_at`]) work on every platform
//! and are public for reuse.

use {
    crate::{Error, Result},
    bytemuck::Pod,
    std::{
        fmt,
        fs::{File, OpenOptions},
        io,
        marker::PhantomData,
        mem::size_of,
        path::Path,
        sync::{PoisonError, RwLock},
    },
};

// On platforms without positional I/O, keep each seek and its I/O together.
#[cfg(not(any(unix, windows)))]
static POSITIONAL_IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Reads up to `buf.len()` bytes from `file` at byte `offset` and returns
/// how many were read; `0` means the file ends at `offset`. Doesn't move the
/// cursor on Unix.
///
/// # Errors
/// The error of the operating system.
pub fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_at(file, buf, offset);
    #[cfg(windows)]
    return std::os::windows::fs::FileExt::seek_read(file, buf, offset);
    #[cfg(not(any(unix, windows)))]
    {
        use std::io::{Read, Seek, SeekFrom};
        let _guard = POSITIONAL_IO_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = file;
        file.seek(SeekFrom::Start(offset))?;
        file.read(buf)
    }
}

/// Writes up to `buf.len()` bytes to `file` at byte `offset`, extending the
/// file if needed, and returns how many were written. Doesn't move the
/// cursor on Unix.
///
/// # Errors
/// The error of the operating system.
pub fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::write_at(file, buf, offset);
    #[cfg(windows)]
    return std::os::windows::fs::FileExt::seek_write(file, buf, offset);
    #[cfg(not(any(unix, windows)))]
    {
        use std::io::{Seek, SeekFrom, Write};
        let _guard = POSITIONAL_IO_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = file;
        file.seek(SeekFrom::Start(offset))?;
        file.write(buf)
    }
}

/// Reads exactly `buf.len()` bytes from `file` at byte `offset` with
/// [`read_at`], retrying interrupted and partial reads.
///
/// # Errors
/// [`UnexpectedEof`](io::ErrorKind::UnexpectedEof) if the file ends first,
/// or the error of the operating system.
pub fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match read_at(file, buf, offset) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "failed to fill the whole buffer",
                ));
            }
            Ok(read) => {
                buf = &mut buf[read..];
                offset += read as u64;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// Writes all of `buf` to `file` at byte `offset` with [`write_at`],
/// retrying interrupted and partial writes.
///
/// # Errors
/// [`WriteZero`](io::ErrorKind::WriteZero) if nothing could be written, or
/// the error of the operating system.
pub fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match write_at(file, buf, offset) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write the whole buffer",
                ));
            }
            Ok(written) => {
                buf = &buf[written..];
                offset += written as u64;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// Byte offset of the element `index` of `T`.
///
/// # Errors
/// [`CapacityOverflow`](Error::CapacityOverflow) if it does not fit `u64`.
pub fn byte_offset<T>(index: usize) -> Result<u64> {
    (index as u64).checked_mul(size_of::<T>() as u64).ok_or(Error::CapacityOverflow)
}

fn slice_byte_offsets<T>(index: usize, count: usize) -> Result<(u64, u64)> {
    let end = index.checked_add(count).ok_or(Error::CapacityOverflow)?;
    Ok((byte_offset::<T>(index)?, byte_offset::<T>(end)?))
}

/// Elements of `T` stored in a file, read and written one call at a time
/// (C# `FileArrayMemory`).
///
/// The length is the file size divided by the element size; writing past
/// the end extends the file with zeroed elements, which are valid for any
/// [`Pod`] type.
///
/// Threads sharing one array can access in-bounds ranges concurrently.
/// Changes to the length are exclusive, and each successful append returns
/// the index it wrote. Callers coordinate accesses to overlapping ranges and
/// changes made through the underlying file or a separate array themselves.
///
/// ```
/// use platform_mem::FileArray;
///
/// let array = FileArray::<u32>::temp()?;
/// array.set(2, 7)?;
/// assert_eq!(array.len()?, 3);
/// assert_eq!(array.get(0)?, Some(0));
/// assert_eq!(array.get(2)?, Some(7));
/// assert_eq!(array.get(3)?, None);
/// array.push(8)?;
/// assert_eq!(array.to_vec()?, [0, 0, 7, 8]);
/// # Ok::<_, platform_mem::Error>(())
/// ```
#[doc(alias = "FileArrayMemory")]
pub struct FileArray<T> {
    file: File,
    resize: RwLock<()>,
    _marker: PhantomData<T>,
}

impl<T: Pod> FileArray<T> {
    const NOT_ZST: () =
        assert!(size_of::<T>() != 0, "zero-sized elements can't be stored in a file");

    /// Uses an opened file, which must be readable and writable.
    pub const fn new(file: File) -> Self {
        let () = Self::NOT_ZST;
        Self { file, resize: RwLock::new(()), _marker: PhantomData }
    }

    /// Opens (or creates) the file at `path`, keeping its contents.
    pub fn from_path<P: AsRef<Path>>(path: P) -> Result<Self> {
        let file =
            OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
        log::debug!("opened {file:?} as an array of {}", std::any::type_name::<T>());
        Ok(Self::new(file))
    }

    /// Uses a new temporary file, deleted when closed.
    pub fn temp() -> Result<Self> {
        Ok(Self::new(tempfile::tempfile()?))
    }

    /// The underlying file. Access through this handle bypasses the array's
    /// synchronization.
    pub const fn file(&self) -> &File {
        &self.file
    }

    /// Returns the underlying file.
    pub fn into_file(self) -> File {
        self.file
    }

    /// Number of whole elements in the file (C# `Size` counts bytes).
    pub fn len(&self) -> Result<usize> {
        let _guard = self.resize.read().unwrap_or_else(PoisonError::into_inner);
        self.file_len()
    }

    fn file_len(&self) -> Result<usize> {
        let bytes = self.file.metadata()?.len();
        usize::try_from(bytes / size_of::<T>() as u64).map_err(|_| Error::CapacityOverflow)
    }

    /// Whether the file holds no whole element.
    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// The element at `index`, or `None` if it is past the end. C#
    /// `FileArrayMemory` throws on an out-of-range read.
    pub fn get(&self, index: usize) -> Result<Option<T>> {
        let _guard = self.resize.read().unwrap_or_else(PoisonError::into_inner);
        if index >= self.file_len()? {
            return Ok(None);
        }
        let mut value = T::zeroed();
        self.read_slice_at(index, std::slice::from_mut(&mut value))?;
        Ok(Some(value))
    }

    /// Writes `value` at `index`, extending the file with zeroed elements
    /// if needed.
    pub fn set(&self, index: usize, value: T) -> Result<()> {
        self.write_slice(index, &[value])
    }

    /// Appends `value` and returns its index.
    pub fn push(&self, value: T) -> Result<usize> {
        let _guard = self.resize.write().unwrap_or_else(PoisonError::into_inner);
        let index = self.file_len()?;
        let (offset, _) = slice_byte_offsets::<T>(index, 1)?;
        write_all_at(&self.file, bytemuck::bytes_of(&value), offset)?;
        Ok(index)
    }

    /// Fills `buf` with the elements starting at `index`.
    ///
    /// # Errors
    /// [`OutOfBounds`](Error::OutOfBounds) if any requested element is past
    /// the end.
    pub fn read_slice(&self, index: usize, buf: &mut [T]) -> Result<()> {
        let _guard = self.resize.read().unwrap_or_else(PoisonError::into_inner);
        let len = self.file_len()?;
        if buf.len() > len.saturating_sub(index) {
            return Err(Error::OutOfBounds { index: index.max(len), len });
        }
        self.read_slice_at(index, buf)
    }

    fn read_slice_at(&self, index: usize, buf: &mut [T]) -> Result<()> {
        read_exact_at(&self.file, bytemuck::cast_slice_mut(buf), byte_offset::<T>(index)?)?;
        Ok(())
    }

    /// Writes `values` starting at `index`, extending the file with zeroed
    /// elements if needed.
    pub fn write_slice(&self, index: usize, values: &[T]) -> Result<()> {
        let (offset, end) = slice_byte_offsets::<T>(index, values.len())?;
        let bytes = bytemuck::cast_slice(values);
        if bytes.is_empty() {
            return Ok(());
        }
        {
            // A truncation must wait until an in-bounds write has finished.
            let _guard = self.resize.read().unwrap_or_else(PoisonError::into_inner);
            if end <= self.file.metadata()?.len() {
                write_all_at(&self.file, bytes, offset)?;
                return Ok(());
            }
        }
        let _guard = self.resize.write().unwrap_or_else(PoisonError::into_inner);
        write_all_at(&self.file, bytes, offset)?;
        Ok(())
    }

    /// Reads every element.
    pub fn to_vec(&self) -> Result<Vec<T>> {
        let _guard = self.resize.read().unwrap_or_else(PoisonError::into_inner);
        let mut values = vec![T::zeroed(); self.file_len()?];
        self.read_slice_at(0, &mut values)?;
        Ok(values)
    }

    /// Truncates the file or extends it with zeroed elements.
    pub fn set_len(&self, len: usize) -> Result<()> {
        let offset = byte_offset::<T>(len)?;
        log::trace!("resizing {:?} to {len} elements", self.file);
        let _guard = self.resize.write().unwrap_or_else(PoisonError::into_inner);
        self.file.set_len(offset)?;
        Ok(())
    }

    /// Flushes the data and metadata to the disk.
    pub fn sync(&self) -> Result<()> {
        self.file.sync_all()?;
        log::trace!("synced {:?}", self.file);
        Ok(())
    }
}

impl<T> fmt::Debug for FileArray<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileArray").field("file", &self.file).finish()
    }
}
