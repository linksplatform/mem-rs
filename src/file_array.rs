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
    },
};

/// Reads up to `buf.len()` bytes from `file` at byte `offset` and returns
/// how many were read; `0` means the file ends at `offset`. Doesn't move the
/// cursor on Unix and Windows.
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
        let mut file = file;
        file.seek(SeekFrom::Start(offset))?;
        file.read(buf)
    }
}

/// Writes up to `buf.len()` bytes to `file` at byte `offset`, extending the
/// file if needed, and returns how many were written. Doesn't move the
/// cursor on Unix and Windows.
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
    index
        .checked_mul(size_of::<T>())
        .and_then(|bytes| u64::try_from(bytes).ok())
        .ok_or(Error::CapacityOverflow)
}

/// Elements of `T` stored in a file, read and written one call at a time
/// (C# `FileArrayMemory`).
///
/// The length is the file size divided by the element size; writing past
/// the end extends the file with zeroed elements, which are valid for any
/// [`Pod`] type. Every method takes `&self`, so the array can be shared
/// between threads.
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
    _marker: PhantomData<T>,
}

impl<T: Pod> FileArray<T> {
    const NOT_ZST: () =
        assert!(size_of::<T>() != 0, "zero-sized elements can't be stored in a file");

    /// Uses an opened file, which must be readable and writable.
    pub const fn new(file: File) -> Self {
        let () = Self::NOT_ZST;
        Self { file, _marker: PhantomData }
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

    /// The underlying file.
    pub const fn file(&self) -> &File {
        &self.file
    }

    /// Returns the underlying file.
    pub fn into_file(self) -> File {
        self.file
    }

    /// Number of whole elements in the file (C# `Size` counts bytes).
    pub fn len(&self) -> Result<usize> {
        let bytes = self.file.metadata()?.len();
        usize::try_from(bytes / size_of::<T>() as u64).map_err(|_| Error::CapacityOverflow)
    }

    /// Whether the file holds no whole element.
    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// The element at `index`, or `None` if it is past the end (C# returns
    /// a default value instead).
    pub fn get(&self, index: usize) -> Result<Option<T>> {
        if index >= self.len()? {
            return Ok(None);
        }
        let mut value = T::zeroed();
        read_exact_at(&self.file, bytemuck::bytes_of_mut(&mut value), byte_offset::<T>(index)?)?;
        Ok(Some(value))
    }

    /// Writes `value` at `index`, extending the file with zeroed elements
    /// if needed.
    pub fn set(&self, index: usize, value: T) -> Result<()> {
        self.write_slice(index, &[value])
    }

    /// Appends `value` and returns its index.
    pub fn push(&self, value: T) -> Result<usize> {
        let index = self.len()?;
        self.set(index, value)?;
        Ok(index)
    }

    /// Fills `buf` with the elements starting at `index`.
    ///
    /// # Errors
    /// [`OverGrow`](Error::OverGrow) if the elements are past the end.
    pub fn read_slice(&self, index: usize, buf: &mut [T]) -> Result<()> {
        let available = self.len()?.saturating_sub(index);
        if buf.len() > available {
            return Err(Error::OverGrow { to_grow: buf.len(), available });
        }
        read_exact_at(&self.file, bytemuck::cast_slice_mut(buf), byte_offset::<T>(index)?)?;
        Ok(())
    }

    /// Writes `values` starting at `index`, extending the file with zeroed
    /// elements if needed.
    pub fn write_slice(&self, index: usize, values: &[T]) -> Result<()> {
        byte_offset::<T>(index.checked_add(values.len()).ok_or(Error::CapacityOverflow)?)?;
        write_all_at(&self.file, bytemuck::cast_slice(values), byte_offset::<T>(index)?)?;
        Ok(())
    }

    /// Reads every element.
    pub fn to_vec(&self) -> Result<Vec<T>> {
        let mut values = vec![T::zeroed(); self.len()?];
        self.read_slice(0, &mut values)?;
        Ok(values)
    }

    /// Truncates the file or extends it with zeroed elements.
    pub fn set_len(&self, len: usize) -> Result<()> {
        log::trace!("resizing {:?} to {len} elements", self.file);
        self.file.set_len(byte_offset::<T>(len)?)?;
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
