//! Exact mappings never extend a short file, including an empty one.

use super::{Flusher, MappedFile};
use crate::{DefaultMapper, Error, Mapper, RawMem, RawPlace, Result, View, map::NativeView};
use bytemuck::{AnyBitPattern, Pod};
use std::{
    fs::File,
    io,
    marker::PhantomData,
    mem::MaybeUninit,
    ops::Deref,
    path::Path,
    sync::{Arc, Mutex},
};

fn length<T>(file: &File) -> Result<usize> {
    if size_of::<T>() == 0 || align_of::<T>() > crate::capacity::MIN_PAGE_SIZE {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "invalid mapped element layout").into()
        );
    }
    let len = usize::try_from(file.metadata()?.len()).map_err(|_| Error::CapacityOverflow)?;
    crate::capacity::bytes_of::<u8>(len)?;
    let trailing = len % size_of::<T>();
    if trailing != 0 {
        log::warn!("ignoring {trailing} trailing bytes of an incomplete element in {file:?}");
    }
    Ok(len)
}

/// An exact read-only native file mapping. Dereferences to complete native-endian
/// elements. [Bytes](Self::bytes) also include any incomplete last element.
///
/// ```compile_fail
/// use platform_mem::ReadOnlyFile;
/// let data = unsafe { ReadOnlyFile::<bool>::open("data") };
/// ```
#[derive(Debug)]
pub struct ReadOnlyFile<T> {
    view: Option<NativeView<false>>,
    item: PhantomData<T>,
}

impl<T: AnyBitPattern> ReadOnlyFile<T> {
    /// Opens an existing file with read permission alone.
    ///
    /// # Safety
    /// Prevent other writers from modifying or truncating the file while mapped.
    pub unsafe fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::open(path)?;
        let len = length::<T>(&file)?;
        let view = (len != 0).then(|| NativeView::read_only(&file, len)).transpose()?;
        Ok(Self { view, item: PhantomData })
    }

    /// All file bytes, without padding.
    pub fn bytes(&self) -> &[u8] {
        self.view.as_ref().map_or(&[], NativeView::bytes)
    }
}

impl<T: AnyBitPattern> Deref for ReadOnlyFile<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        let bytes = self.bytes();
        if bytes.is_empty() {
            return &[];
        }
        // SAFETY: page alignment suffices for T, the length counts only complete
        // elements, and any stored pattern is valid.
        unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len() / size_of::<T>()) }
    }
}

/// An existing file mapped read-write at its exact byte length. Only complete
/// plain-data elements are writable. Neither growth nor shrinkage is allowed.
///
/// Call [sync](Self::sync) to observe durability errors before dropping it.
#[derive(Debug)]
pub struct FixedFile<T, M: Mapper = DefaultMapper> {
    buf: RawPlace<T>,
    mapped: Arc<MappedFile<M::View>>,
}

impl<T: Pod> FixedFile<T> {
    /// Opens an existing file without padding or truncation.
    ///
    /// # Safety
    /// Ensure exclusive access to the file for the mapping's lifetime.
    pub unsafe fn open(path: impl AsRef<Path>) -> Result<Self> {
        // SAFETY: forwarded from the caller.
        unsafe { Self::open_with_mapper(path) }
    }
}

impl<T: Pod, M: Mapper> FixedFile<T, M> {
    /// Like [open](FixedFile::open), using the selected mapper.
    ///
    /// # Safety
    /// Ensure exclusive access to the file for the mapping's lifetime.
    pub unsafe fn open_with_mapper(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::options().read(true).write(true).open(path)?;
        let len = length::<T>(&file)?;
        let mut buf = RawPlace::dangling();
        let view = if len == 0 {
            None
        } else {
            // SAFETY: the caller owns the file exclusively, and len is its current size.
            let mut view = unsafe { M::map_file(&file, len)? };
            if view.len() < len {
                return Err(io::Error::other("short fixed mapping").into());
            }
            let count = len / size_of::<T>();
            // SAFETY: View provides page alignment and T is plain data. The view
            // stays alive and never moves its contents.
            unsafe {
                buf.set_buffer(
                    std::ptr::NonNull::new(view.as_mut_ptr().cast()).expect("valid view"),
                    count,
                );
                buf.set_len(count);
            }
            Some(view)
        };
        Ok(Self { buf, mapped: Arc::new(MappedFile { file, view: Mutex::new(view) }) })
    }

    /// Flushes the mapping and syncs the file to disk.
    pub fn sync(&self) -> io::Result<()> {
        self.mapped.sync()
    }

    /// A weak handle for background synchronization.
    pub fn flusher(&self) -> Flusher<M::View> {
        Flusher { mapped: Arc::downgrade(&self.mapped) }
    }
}

impl<T: Pod, M: Mapper> RawMem for FixedFile<T, M> {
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
        if addition != 0 {
            return Err(Error::OverGrow { to_grow: addition, available: 0 });
        }
        fill(0, (self.allocated_mut(), &mut []));
        Ok(&mut [])
    }
    fn shrink(&mut self, count: usize) -> Result<()> {
        if count != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "fixed file length").into());
        }
        Ok(())
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.len())
    }
}

crate::impl_slice_access! { impl[T: Pod, M: Mapper] for FixedFile<T,M> => T; }

impl<T, M: Mapper> Drop for FixedFile<T, M> {
    fn drop(&mut self) {
        if let Err(error) = self.mapped.sync() {
            log::error!("failed to sync fixed file on drop: {error}");
        }
    }
}
