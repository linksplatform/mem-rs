//! Memory-mapped files: [`FileMapped`], the file and view it shares with
//! [`Flusher`]s ([`MappedFile`]), and its remap primitives.

#[cfg(windows)]
mod windows;

use {
    crate::{
        Error::CapacityOverflow,
        RawMem, Resizable, Result, capacity,
        map::{DefaultMapper, Mapper, View},
        raw_place::RawPlace,
        resizable, utils,
    },
    std::{
        alloc::Layout,
        fmt::{self, Formatter},
        fs::File,
        io,
        mem::{self, MaybeUninit},
        ops::{Range, RangeBounds},
        path::Path,
        sync::{
            Arc, Mutex, MutexGuard, PoisonError, Weak,
            atomic::{AtomicUsize, Ordering},
        },
    },
};

/// A file and its current view, shared by a [`FileMapped`] and its
/// [`Flusher`]s.
pub struct MappedFile<V> {
    view: Mutex<Option<V>>,
    file: File,
}

impl<V: View> MappedFile<V> {
    /// A file with nothing mapped.
    pub const fn new(file: File) -> Self {
        Self { view: Mutex::new(None), file }
    }

    /// The underlying file.
    ///
    /// # Safety
    /// See [`FileMapped::file`].
    pub const unsafe fn file(&self) -> &File {
        &self.file
    }

    /// Locks the current view for reading. A view poisoned by a panic is
    /// still returned, because replacing a view cannot leave it half-done.
    pub fn view(&self) -> ViewGuard<'_, V> {
        // SAFETY: the guard only gives shared access to the view.
        ViewGuard { guard: unsafe { self.view_mut() } }
    }

    /// Locks the current view for replacing it or writing through it.
    ///
    /// # Safety
    /// Nothing else may use the mapped memory meanwhile, such as the
    /// [`FileMapped`] that owns this file: it keeps pointers into the view.
    pub unsafe fn view_mut(&self) -> MutexGuard<'_, Option<V>> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Number of mapped bytes.
    pub fn mapped_bytes(&self) -> usize {
        self.view().as_ref().map_or(0, View::len)
    }

    /// Writes the modified mapped bytes to the file and waits until the
    /// system has them, without syncing the file to disk.
    pub fn flush(&self) -> io::Result<()> {
        self.view().as_ref().map_or(Ok(()), View::flush)
    }

    /// Starts writing the modified mapped bytes to the file without waiting.
    pub fn flush_async(&self) -> io::Result<()> {
        self.view().as_ref().map_or(Ok(()), View::flush_async)
    }

    /// [`flush`](Self::flush) of the `len` bytes at `offset`.
    pub fn flush_range(&self, offset: usize, len: usize) -> io::Result<()> {
        self.view().as_ref().map_or_else(
            || crate::map::page_range(offset, len, 0).map(drop),
            |view| view.flush_range(offset, len),
        )
    }

    /// [`flush`](Self::flush)es the view and syncs the file to disk.
    pub fn sync(&self) -> io::Result<()> {
        self.flush()?;
        self.file.sync_all()?;
        log::trace!("synced {:?}", self.file);
        Ok(())
    }
}

/// Shared access to the locked view of a [`MappedFile`]; flushing through it
/// is fine, replacing the view is not.
pub struct ViewGuard<'a, V> {
    guard: MutexGuard<'a, Option<V>>,
}

impl<V> std::ops::Deref for ViewGuard<'_, V> {
    type Target = Option<V>;

    fn deref(&self) -> &Option<V> {
        &self.guard
    }
}

impl<V: fmt::Debug> fmt::Debug for ViewGuard<'_, V> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.guard, f)
    }
}

impl<V: fmt::Debug> fmt::Debug for MappedFile<V> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("MappedFile").field("view", &self.view).field("file", &self.file).finish()
    }
}

/// A handle that flushes a [`FileMapped`] from another thread or task,
/// for example on a timer, while the owner keeps growing and writing.
///
/// It does not keep the memory alive: once the owner is dropped, flushing
/// reports [`BrokenPipe`](io::ErrorKind::BrokenPipe).
///
/// ```
/// use platform_mem::{FileMapped, RawMem};
///
/// let mut mem = FileMapped::<u64>::new(tempfile::tempfile()?)?;
/// let flusher = mem.flusher();
/// let thread = std::thread::spawn(move || flusher.sync());
/// mem.grow_filled(1000, 7)?;
/// thread.join().unwrap()?;
/// drop(mem);
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
pub struct Flusher<V> {
    mapped: Weak<MappedFile<V>>,
}

impl<V: View> Flusher<V> {
    fn upgrade(&self) -> io::Result<Arc<MappedFile<V>>> {
        self.mapped.upgrade().ok_or_else(|| {
            io::Error::new(io::ErrorKind::BrokenPipe, "the mapped memory was dropped")
        })
    }

    /// Whether the memory still exists.
    pub fn is_alive(&self) -> bool {
        self.mapped.strong_count() > 0
    }

    /// See [`MappedFile::flush`].
    pub fn flush(&self) -> io::Result<()> {
        self.upgrade()?.flush()
    }

    /// See [`MappedFile::flush_async`].
    pub fn flush_async(&self) -> io::Result<()> {
        self.upgrade()?.flush_async()
    }

    /// See [`MappedFile::sync`].
    pub fn sync(&self) -> io::Result<()> {
        self.upgrade()?.sync()
    }
}

impl<V> Clone for Flusher<V> {
    fn clone(&self) -> Self {
        Self { mapped: self.mapped.clone() }
    }
}

impl<V> fmt::Debug for Flusher<V> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Flusher").field("alive", &(self.mapped.strong_count() > 0)).finish()
    }
}

/// Memory-mapped file storage.
///
/// Elements are stored directly in a memory-mapped region backed by a file.
/// Growth extends the mapping and file as needed. [`shrink`](RawMem::shrink),
/// [`truncate`](RawMem::truncate), and [`clear`](RawMem::clear) drop elements
/// while keeping the mapping and file size. Use
/// [`set_capacity`](Resizable::set_capacity) or
/// [`shrink_to_fit`](Resizable::shrink_to_fit) to release unused capacity.
/// Data is flushed and synced to disk by [`sync`](Self::sync),
/// [`close`](Self::close), a [`Flusher`] and on drop.
///
/// `M` chooses the [`Mapper`] backend; see [`map`](crate::map).
///
/// Opening a file and changing its capacity keep it at least
/// [`MIN_FILE_SIZE`](Self::MIN_FILE_SIZE) bytes long to satisfy OS-level mmap
/// requirements. [`remap`](Self::remap) provides explicit byte-level control.
///
/// Growth through [`grow_filled`](RawMem::grow_filled),
/// [`grow_zeroed`](RawMem::grow_zeroed), or [`grow_with`](RawMem::grow_with)
/// initializes every added element, overwriting any file data in that region,
/// because stored bytes are not necessarily valid values of `T`. For types that
/// accept any bit pattern, [`open`](Self::open) and
/// [`adopt_stored`](Self::adopt_stored) adopt the stored elements at once, and
/// [`preserving`](Self::preserving) makes growth adopt them as it reaches them.
/// [`grow_zeroed`](RawMem::grow_zeroed) (and its safe form
/// [`grow_zeroable`](RawMem::grow_zeroable)) leaves known-zero bytes untouched
/// on Unix and uses sparse file operations where supported on Windows.
/// Growth writes zeros through the view where the platform cannot guarantee
/// zeros or where an exposed handle may have written to the tail.
///
/// After a resize error the memory remains safe to use. See
/// [`remap`](Self::remap) for the recovery behavior of each platform.
pub struct FileMapped<T, M: Mapper = DefaultMapper> {
    buf: RawPlace<T>,
    mapped: Arc<MappedFile<M::View>>,
    // The contiguous prefix eligible for adoption on growth. This can exceed
    // the currently mapped region and excludes fresh minimum-size padding.
    stored_bytes: u64,
    // Bytes from the original file that growth has yet to reach. A logical
    // shrink can invalidate the contiguous prefix before this range.
    unadopted_bytes: Range<u64>,
    // Whether growth adopts the stored prefix instead of initializing it.
    // Only set where `T: AnyBitPattern` or the caller vouches for the stored
    // elements, so they are a valid `T`.
    preserve_stored: bool,
    // Mapping spare capacity doesn't write it. On Unix, bytes beyond this
    // offset are zero unless a writable handle was exposed there.
    dirty_bytes: u64,
    // An exposed handle can outlive the current mapping, so truncation does
    // not reset this bound. A file handle can write anywhere.
    external_write_end: AtomicUsize,
    // An owned view from map() may still cover bytes past the stored length.
    external_view_end: AtomicUsize,
    for_exchange: bool,
}

impl<T> FileMapped<T> {
    /// Creates a `FileMapped` with the [`DefaultMapper`] from an
    /// already-opened file; see [`with_mapper`](Self::with_mapper).
    pub fn new(file: File) -> io::Result<Self> {
        Self::with_mapper(file)
    }

    /// Opens (or creates) a file at `path` and wraps it in a `FileMapped`
    /// with the [`DefaultMapper`]. The logical slice starts empty. Use
    /// [`open`](Self::open) to adopt existing elements of plain data.
    pub fn from_path<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        Self::from_path_with_mapper(path)
    }

    /// Opens (or creates) a file at `path` and adopts its stored elements;
    /// see [`adopt_stored`](Self::adopt_stored).
    ///
    /// Reopening adopts all complete elements within the file length, which
    /// can include minimum-size padding or reserved space. Trailing bytes of
    /// an incomplete element are left on disk and reported through `log` at
    /// warning level. Store the length separately, as Doublets does in its
    /// header, to know how many elements are in use.
    ///
    /// ```
    /// use platform_mem::{FileMapped, RawMem};
    ///
    /// let path = tempfile::NamedTempFile::new()?.into_temp_path();
    /// std::fs::write(&path, [1_u64, 2, 3].map(u64::to_ne_bytes).concat())?;
    /// assert_eq!(FileMapped::<u64>::open(&path)?[..], [1, 2, 3]);
    ///
    /// FileMapped::<u64>::from_path(&path)?.grow_from_slice(&[1, 2, 3, 4])?;
    /// let mem = FileMapped::<u64>::open(&path)?;
    /// assert_eq!(mem[..5], [1, 2, 3, 4, 0]);
    /// assert_eq!(mem.len() * 8 % 4096, 0);
    /// # Ok::<_, Box<dyn std::error::Error>>(())
    /// ```
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self>
    where
        T: bytemuck::AnyBitPattern,
    {
        Self::open_with_mapper(path)
    }
}

impl<T, M: Mapper> FileMapped<T, M> {
    /// Files shorter than this are extended on opening, because some
    /// systems cannot map empty files.
    pub const MIN_FILE_SIZE: u64 = 4096;

    /// Creates a `FileMapped` from an already-opened file, readable and
    /// writable, mapping it with `M`.
    ///
    /// If the file is shorter than [`MIN_FILE_SIZE`](Self::MIN_FILE_SIZE), it
    /// is extended. The logical slice starts empty. Call
    /// [`adopt_stored`](Self::adopt_stored) to adopt existing elements of plain data.
    pub fn with_mapper(file: File) -> io::Result<Self> {
        let stored_bytes = file.metadata()?.len();
        Self::with_stored_bytes(file, stored_bytes, false)
    }

    fn with_stored_bytes(file: File, stored_bytes: u64, for_exchange: bool) -> io::Result<Self> {
        let file_len = Self::working_file_len(stored_bytes.max(Self::MIN_FILE_SIZE), for_exchange)?;
        if file_len > stored_bytes {
            file.set_len(file_len)?;
        }
        log::debug!("opened {file:?} holding {stored_bytes} bytes, mapped by {}", M::NAME);
        Ok(Self {
            buf: RawPlace::dangling(),
            mapped: Arc::new(MappedFile::new(file)),
            stored_bytes,
            unadopted_bytes: 0..stored_bytes,
            preserve_stored: false,
            dirty_bytes: stored_bytes,
            external_write_end: AtomicUsize::new(0),
            external_view_end: AtomicUsize::new(0),
            for_exchange,
        })
    }

    fn working_file_len(bytes: u64, for_exchange: bool) -> io::Result<u64> {
        if !for_exchange {
            return Ok(bytes);
        }
        let page = capacity::page_size() as u64;
        bytes.div_ceil(page).checked_mul(page).ok_or_else(|| io::Error::other(CapacityOverflow))
    }

    fn open_file(path: &Path) -> io::Result<File> {
        File::options().create(true).truncate(false).read(true).write(true).open(path)
    }

    /// Opens (or creates) a file at `path` and wraps it in a `FileMapped`
    /// mapped with `M`. The logical slice starts empty. Use
    /// [`open_with_mapper`](Self::open_with_mapper) to adopt existing elements of plain data.
    pub fn from_path_with_mapper<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        Self::with_mapper(Self::open_file(path.as_ref())?)
    }

    /// [`open`](FileMapped::open) with the mapper `M`.
    pub fn open_with_mapper<P: AsRef<Path>>(path: P) -> Result<Self>
    where
        T: bytemuck::AnyBitPattern,
    {
        let mut mem = Self::from_path_with_mapper(path)?;
        mem.adopt_stored()?;
        Ok(mem)
    }

    /// Opens or creates a file for exchange with other implementations of the
    /// headerless, native-endian format. The logical slice starts empty.
    ///
    /// Normal reservations use whole pages. Closing or dropping trims spare
    /// capacity while preserving any original bytes still awaiting adoption.
    /// Give the mapping exclusive control of the file and use [`close`](Self::close)
    /// to handle errors.
    pub fn from_path_for_exchange<P: AsRef<Path>>(path: P) -> io::Result<Self>
    where
        T: bytemuck::AnyBitPattern,
    {
        let file = Self::open_file(path.as_ref())?;
        let stored_bytes = file.metadata()?.len();
        Self::with_stored_bytes(file, stored_bytes, true)
    }

    /// Opens a file for exchange and adopts its existing elements. A partial
    /// element returns [`InvalidData`](io::ErrorKind::InvalidData) before resizing.
    pub fn open_for_exchange<P: AsRef<Path>>(path: P) -> Result<Self>
    where
        T: bytemuck::AnyBitPattern,
    {
        let file = Self::open_file(path.as_ref())?;
        let stored_bytes = file.metadata()?.len();
        Self::check_element_boundary(stored_bytes)?;
        let mut mem = Self::with_stored_bytes(file, stored_bytes, true)?;
        mem.adopt_stored()?;
        Ok(mem)
    }

    fn check_element_boundary(bytes: u64) -> io::Result<()> {
        let size = mem::size_of::<T>().max(1) as u64;
        if bytes % size == 0 {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file length {bytes} ends in a partial {size}-byte element"),
        ))
    }

    /// Adopts and returns the remaining complete [stored](Self::stored_len)
    /// elements, preserving their bytes. This requires a type that accepts any
    /// bit pattern, so it needs no `unsafe`.
    ///
    /// Returns an invalid-data error for a partial element in exchange mode.
    /// Other mappings log a warning and adopt just the complete elements.
    pub fn adopt_stored(&mut self) -> Result<&mut [T]>
    where
        T: bytemuck::AnyBitPattern,
    {
        let element_size = mem::size_of::<T>().max(1) as u64;
        let trailing = self.stored_bytes % element_size;
        if self.for_exchange {
            Self::check_element_boundary(self.stored_bytes)?;
        } else if trailing != 0 {
            log::warn!(
                "ignoring {trailing} trailing bytes of an incomplete {element_size}-byte element in {:?}",
                self.mapped.file
            );
        }
        let addition = self.stored_len().saturating_sub(self.buf.len());
        // SAFETY: the tail is stored in the file, and any bytes are a valid `T`.
        unsafe { self.grow_assumed(addition) }
    }

    /// Makes growth adopt [stored](Self::stored_len) elements as it reaches
    /// them, initializing only the elements past the stored prefix.
    ///
    /// This suits callers that grow a reopened file in stages, such as a
    /// Doublets store. It requires a type that accepts any bit pattern, so it
    /// needs no `unsafe`. Without it, growth initializes every added element.
    ///
    /// ```
    /// use platform_mem::{FileMapped, RawMem};
    ///
    /// let path = tempfile::NamedTempFile::new()?.into_temp_path();
    /// std::fs::write(&path, [1_u64, 2, 3].map(u64::to_ne_bytes).concat())?;
    ///
    /// let mut mem = FileMapped::<u64>::from_path(&path)?.preserving();
    /// assert_eq!(mem.grow_filled(2, 9)?, [1, 2]);
    /// assert_eq!(mem.grow_filled(2, 9)?, [3, 9]);
    ///
    /// let mut mem = FileMapped::<u64>::from_path(&path)?;
    /// assert_eq!(mem.grow_filled(2, 9)?, [9, 9]);
    /// # Ok::<_, Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// Types with invalid bit patterns cannot opt in:
    ///
    /// ```compile_fail
    /// use platform_mem::FileMapped;
    ///
    /// let mem = FileMapped::<String>::new(tempfile::tempfile()?)?.preserving();
    /// # Ok::<_, Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn preserving(self) -> Self
    where
        T: bytemuck::AnyBitPattern,
    {
        // SAFETY: any bytes are a valid `T`.
        unsafe { self.preserving_unchecked() }
    }

    /// [`preserving`](Self::preserving) for types that do not implement
    /// [`AnyBitPattern`](bytemuck::AnyBitPattern), such as plain data from
    /// another crate.
    ///
    /// # Safety
    /// Every complete element that growth adopts from the file must be a
    /// valid `T`. Types such as `bool`, `char`, references, or `String` do not
    /// meet this for arbitrary file contents.
    #[must_use]
    pub unsafe fn preserving_unchecked(mut self) -> Self {
        self.preserve_stored = true;
        self
    }

    /// Whether growth adopts stored elements; see
    /// [`preserving`](Self::preserving).
    pub fn is_preserving(&self) -> bool {
        self.preserve_stored
    }

    /// The underlying file. Access through this handle makes future zeroed
    /// growth explicitly clear the uninitialized tail.
    ///
    /// # Safety
    /// The file must not be shortened below the mapped region, which would
    /// make accesses to the mapped elements fault. Writes must respect the
    /// validity and aliasing rules of the initialized elements. Independent
    /// mappings made from this handle must permit this object's resizes and close.
    pub unsafe fn file(&self) -> &File {
        self.external_write_end.store(usize::MAX, Ordering::Relaxed);
        &self.mapped.file
    }

    /// The file and view shared with the [`Flusher`]s. It is not handed
    /// out as an `Arc`, which would outlive this borrow and see the elements
    /// change. Access through this handle makes future zeroed growth
    /// explicitly clear the uninitialized tail.
    pub fn mapped(&self) -> &MappedFile<M::View> {
        self.external_write_end.store(usize::MAX, Ordering::Relaxed);
        &self.mapped
    }

    /// A handle that flushes this memory from other threads.
    pub fn flusher(&self) -> Flusher<M::View> {
        Flusher { mapped: Arc::downgrade(&self.mapped) }
    }

    /// The pointer, length and capacity of the mapped elements.
    pub const fn place(&self) -> &RawPlace<T> {
        &self.buf
    }

    /// The current view of the file, if anything is mapped, for reading or
    /// flushing.
    pub fn view(&self) -> ViewGuard<'_, M::View> {
        self.mapped.view()
    }

    /// Number of bytes of the file that are currently mapped.
    pub fn mapped_bytes(&self) -> u64 {
        self.mapped.mapped_bytes() as u64
    }

    /// Number of complete elements in the stored prefix that
    /// [`adopt_stored`](Self::adopt_stored) and [preserving](Self::preserving)
    /// growth adopt. Other growth initializes every added element. A logical
    /// shrink ends the prefix at the new length.
    pub fn stored_len(&self) -> usize {
        let stored = self.stored_bytes / mem::size_of::<T>().max(1) as u64;
        usize::try_from(stored).unwrap_or(usize::MAX)
    }

    /// Flushes the mapped elements and syncs the file to disk, reporting
    /// errors that a drop would ignore.
    pub fn sync(&self) -> io::Result<()> {
        self.mapped.sync()
    }

    /// Writes the modified elements to the file and waits until the system
    /// has them, without syncing the file to disk; see [`sync`](Self::sync).
    pub fn flush(&self) -> io::Result<()> {
        self.mapped.flush()
    }

    /// Starts writing the modified elements to the file without waiting.
    pub fn flush_async(&self) -> io::Result<()> {
        self.mapped.flush_async()
    }

    /// [`flush`](Self::flush) of the elements in `range`.
    ///
    /// # Panics
    /// Panics if `range` is out of the bounds of the elements.
    pub fn flush_range<R: RangeBounds<usize>>(&self, range: R) -> io::Result<()> {
        let range = utils::range(range, self.buf.len());
        let size = mem::size_of::<T>();
        self.mapped.flush_range(range.start * size, range.len() * size)
    }

    /// Drops the elements, syncs the file and closes it, reporting the errors
    /// that a drop would ignore. Exchange mappings trim spare capacity.
    pub fn close(mut self) -> io::Result<()> {
        if self.for_exchange {
            return self.finish_exchange();
        }
        self.buf.truncate(0);
        let result = self.sync();
        // Nothing is left to sync when `self` is dropped.
        self.buf.forget();
        // SAFETY: the elements are forgotten, so nothing uses the view.
        *unsafe { self.mapped.view_mut() } = None;
        log::debug!("closed {:?}", self.mapped.file);
        result
    }

    fn finish_exchange(&mut self) -> io::Result<()> {
        // After it unmaps, close must not be attempted again by Drop.
        self.for_exchange = false;
        let mut length = self.stored_bytes;
        if !self.unadopted_bytes.is_empty() {
            length = length.max(self.unadopted_bytes.end);
        }
        self.buf.truncate(0);
        self.buf.forget();
        let flushed = self.flush();
        // SAFETY: the initialized elements have been released.
        *unsafe { self.mapped.view_mut() } = None;
        flushed?;

        let file = &self.mapped.file;
        let current_length = file.metadata()?.len();
        if length < current_length {
            self.check_external_views(length)?;
            file.set_len(length)?;
        }
        file.sync_all()
    }

    fn check_external_views(&self, length: u64) -> io::Result<()> {
        if length < self.external_view_end.load(Ordering::Relaxed) as u64 {
            return Err(io::Error::other("an independent view may still cover the file tail"));
        }
        Ok(())
    }

    /// Maps the first `bytes` bytes of the file, or nothing for zero bytes.
    /// The current view is not changed; see [`adopt_view`](Self::adopt_view).
    ///
    /// Unless the mapper [extends files](Mapper::EXTENDS_FILE), the file
    /// must already be that long. In exchange mode, an owned view prevents
    /// truncation below its length because the view can outlive the mapping.
    /// Use [`view`](Self::view) to borrow the current mapping.
    pub fn map(&self, bytes: u64) -> io::Result<Option<M::View>> {
        let view = self.map_view(bytes)?;
        if let Some(view) = &view {
            self.external_write_end.fetch_max(view.len(), Ordering::Relaxed);
            if self.for_exchange {
                self.external_view_end.fetch_max(view.len(), Ordering::Relaxed);
            }
        }
        Ok(view)
    }

    fn map_view(&self, bytes: u64) -> io::Result<Option<M::View>> {
        let len = usize::try_from(bytes).map_err(|_| io::Error::other(CapacityOverflow))?;
        if len == 0 {
            return Ok(None);
        }
        if !M::EXTENDS_FILE && self.mapped.file.metadata()?.len() < bytes {
            let error = format!("cannot map {bytes} bytes past the end of {:?}", self.mapped.file);
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, error));
        }
        // SAFETY: like every memory map, the view is only valid while other
        // processes do not truncate the file, which `FileMapped` assumes.
        let view = unsafe { M::map_file(&self.mapped.file, len) };
        match &view {
            Ok(view) => log::trace!("mapped {len} bytes of {:?} at {:?}", self.mapped.file, view),
            Err(error) => {
                log::warn!("failed to map {len} bytes of {:?}: {error}", self.mapped.file)
            }
        }
        view.map(Some)
    }

    /// Makes `view` the current view, dropping (and unmapping) the previous
    /// one. `None` unmaps everything.
    ///
    /// # Panics
    /// Panics if `view` is too short for the initialized elements.
    ///
    /// # Safety
    /// `view` must map this file from its start, so the initialized elements
    /// stay the same.
    pub unsafe fn adopt_view(&mut self, view: Option<M::View>) {
        self.dirty_bytes = self.dirty_bytes.max(view.as_ref().map_or(0, View::len) as u64);
        // SAFETY: the caller guarantees the view is of this file.
        unsafe { self.replace_view(view) };
    }

    /// The view must map this file from its start.
    unsafe fn replace_view(&mut self, view: Option<M::View>) {
        let bytes = view.as_ref().map_or(0, View::len);
        let capacity = bytes / mem::size_of::<T>().max(1);
        assert!(capacity >= self.buf.len(), "the view must cover every initialized element");
        let ptr = {
            // SAFETY: `&mut self` excludes every other user of the view.
            let mut guard = unsafe { self.mapped.view_mut() };
            // The old view is unmapped only now, after its replacement exists.
            *guard = view;
            crate::virtual_mem::view_ptr::<T, _>(guard.as_mut())
        };
        // SAFETY: mapped memory is page-aligned, so it is aligned for `T`,
        // and the caller guarantees that it holds the initialized elements.
        // Without a view the capacity is zero, so no element is left.
        unsafe { self.buf.set_buffer(ptr, capacity) };
    }

    /// Records that the file was resized to `file_len` bytes.
    fn resized(&mut self, file_len: u64) {
        // Past the new end, the file reads as zeros when extended again.
        self.dirty_bytes = self.dirty_bytes.min(file_len);
        self.stored_bytes = self.stored_bytes.min(file_len);
        self.unadopted_bytes.end = self.unadopted_bytes.end.min(file_len);
        self.unadopted_bytes.start = self.unadopted_bytes.start.min(self.unadopted_bytes.end);
    }

    /// Resizes the file to `file_len` bytes and maps its first `map_len`
    /// bytes as the new view.
    ///
    /// On systems that allow resizing a mapped file, the current view stays
    /// until its replacement exists. On Windows, a mapper that
    /// [extends files](Mapper::EXTENDS_FILE) grows the same way; otherwise
    /// the view is unmapped first and mapped again if a later step fails.
    /// Either way, after an error the elements are still usable through a
    /// valid view or, if not even the old view could be restored, detached
    /// without being dropped.
    ///
    /// # Panics
    /// Panics if `map_len` is longer than `file_len`, or too short for the
    /// initialized elements.
    pub fn remap(&mut self, file_len: u64, map_len: u64) -> io::Result<()> {
        assert!(map_len <= file_len, "cannot map {map_len} bytes of a {file_len} byte file");
        let initialized = mem::size_of::<T>() as u64 * self.buf.len() as u64;
        assert!(map_len >= initialized, "the view must cover every initialized element");
        log::trace!("remapping {:?} to {map_len} of {file_len} bytes", self.mapped.file);

        if cfg!(unix) {
            return self.remap_live(file_len, map_len);
        }
        if M::EXTENDS_FILE && file_len == self.mapped.file.metadata()?.len().max(map_len) {
            match self.remap_extending(map_len) {
                Ok(()) => return Ok(()),
                Err(error) => log::debug!("falling back to remapping unmapped: {error}"),
            }
        }
        self.remap_unmapped(file_len, map_len)
    }

    /// [`remap`](Self::remap) for systems that allow resizing a mapped file.
    pub fn remap_live(&mut self, file_len: u64, map_len: u64) -> io::Result<()> {
        let old_file_len = self.mapped.file.metadata()?.len();
        if file_len < old_file_len {
            self.check_external_views(file_len)?;
        }
        if file_len > old_file_len {
            self.mapped.file.set_len(file_len)?;
        }
        let view = self.map_view(map_len)?;
        // SAFETY: the view maps this file from its start.
        unsafe { self.replace_view(view) };
        if file_len < old_file_len {
            // The view already stops before `file_len`, so a failed
            // truncation only leaves a longer file.
            self.mapped.file.set_len(file_len)?;
            self.resized(file_len);
        }
        Ok(())
    }

    /// Maps the first `map_len` bytes while the current view stays, letting
    /// a mapper that [extends files](Mapper::EXTENDS_FILE) extend a shorter
    /// file, which works even on Windows. The file is never shortened.
    ///
    /// On error, nothing changes.
    pub fn remap_extending(&mut self, map_len: u64) -> io::Result<()> {
        let view = self.map_view(map_len)?;
        // SAFETY: the view maps the file from its start. A custom mapper can
        // have extended the file, so conservatively account for these bytes.
        unsafe { self.adopt_view(view) };
        Ok(())
    }

    /// [`remap`](Self::remap) for systems that refuse to resize a file while
    /// a view covers the changed bytes, such as Windows, which refuses to
    /// truncate a mapped file.
    pub fn remap_unmapped(&mut self, file_len: u64, map_len: u64) -> io::Result<()> {
        if self.for_exchange && file_len < self.mapped.file.metadata()?.len() {
            self.check_external_views(file_len)?;
        }
        self.remap_unmapped_with(map_len, |mem| {
            mem.mapped.file.set_len(file_len)?;
            mem.resized(file_len);
            mem.map_view(map_len)
        })
    }

    fn remap_unmapped_with(
        &mut self,
        map_len: u64,
        remap: impl FnOnce(&mut Self) -> io::Result<Option<M::View>>,
    ) -> io::Result<()> {
        // Both the old view and the new length cover the initialized
        // elements, and the file keeps at least this many bytes even if
        // resizing fails.
        let restore_len = self.mapped_bytes().min(map_len);
        // SAFETY: `&mut self` excludes other users, and the elements are not
        // touched until a view is adopted or they are forgotten below.
        *unsafe { self.mapped.view_mut() } = None;
        let error = match remap(self) {
            Ok(view) => {
                // SAFETY: the view maps this file from its start.
                unsafe { self.replace_view(view) };
                return Ok(());
            }
            Err(error) => error,
        };
        log::warn!(
            "failed to remap {:?}, restoring {restore_len} bytes: {error}",
            self.mapped.file
        );
        match self.map_view(restore_len) {
            // SAFETY: the view maps this file from its start.
            Ok(Some(view)) => unsafe { self.replace_view(Some(view)) },
            // Nothing is mapped, so detach the elements without dropping
            // them. They stay in the file, and only preserving growth adopts
            // them again.
            _ => self.buf.forget(),
        }
        Err(error)
    }

    fn growth_layout(&self, addition: usize) -> Result<(usize, u64, usize)> {
        let len = self.buf.len().checked_add(addition).ok_or(CapacityOverflow)?;
        let bytes = Layout::array::<T>(len).map_err(|_| CapacityOverflow)?.size() as u64;
        // Stored bytes are valid only for types that accept any bit pattern,
        // which `preserving` requires, or as `preserving_unchecked` promises.
        let inited = if self.preserve_stored {
            self.stored_len().saturating_sub(self.buf.len()).min(addition)
        } else {
            0
        };
        Ok((len, bytes, inited))
    }

    fn map_growth(&mut self, len: usize, bytes: u64) -> io::Result<()> {
        if len > self.buf.capacity() {
            let map_len = Self::working_file_len(bytes, self.for_exchange)?;
            let file_len = self.mapped.file.metadata()?.len().max(map_len);
            self.remap(file_len, map_len)?;
        }
        Ok(())
    }

    /// The view must cover the new length, the first `inited` added elements
    /// must be valid, and `fill` must initialize the rest.
    unsafe fn finish_growth(
        &mut self,
        addition: usize,
        bytes: u64,
        inited: usize,
        fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
    ) -> &mut [T] {
        // The callback can write the entire requested region, even if it
        // later panics and leaves the initialized length unchanged.
        self.dirty_bytes = self.dirty_bytes.max(bytes);
        // SAFETY: the view covers `len` elements, the first `inited` elements
        // of the tail are valid stored ones (see `growth_layout`), and the
        // caller initializes the rest with `fill`.
        let grown = unsafe { self.buf.fill_tail(addition, inited, fill) };
        // Only after `fill` returns: a panicking `fill` keeps the length, and
        // its partially written tail must not be adopted as stored either.
        self.stored_bytes = self.stored_bytes.max(bytes);
        self.unadopted_bytes.start =
            self.unadopted_bytes.start.max(bytes).min(self.unadopted_bytes.end);
        grown
    }

    #[cfg(windows)]
    fn try_zero_sparse_growth(&mut self, range: Range<u64>) -> io::Result<bool> {
        if range.is_empty() {
            return Ok(false);
        }
        let controls = match windows::SparseControls::new(&self.mapped.file) {
            Ok(controls) => controls,
            Err(error) => {
                log::trace!("could not mark {:?} sparse: {error}", self.mapped.file);
                return Ok(false);
            }
        };

        let growth_length = Self::working_file_len(range.end, self.for_exchange)?;
        let old_file_len = self.mapped.file.metadata()?.len();
        let map_len = self.mapped_bytes().max(growth_length);
        let mut sparse = false;
        // Issue the zeroing operation between views so that memory-mapped
        // access sees the result. Preserve any spare capacity already mapped.
        self.remap_unmapped_with(map_len, |mem| {
            let file = &mem.mapped.file;
            if growth_length > old_file_len {
                if let Err(error) = file.set_len(growth_length) {
                    // An extending mapper can still work with another view
                    // of the file present. The mapped fill will zero its tail.
                    if M::EXTENDS_FILE && map_len == growth_length {
                        log::trace!("could not extend {file:?} for sparse growth: {error}");
                        return mem.map_view(map_len);
                    }
                    return Err(error);
                }
            }
            match controls.zero(file, range) {
                Ok(()) => sparse = true,
                Err(error) => log::trace!("could not zero the sparse tail of {file:?}: {error}"),
            }
            mem.map_view(map_len)
        })?;
        Ok(sparse)
    }
}

impl<T, M: Mapper> RawMem for FileMapped<T, M> {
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
        let (len, bytes, inited) = self.growth_layout(addition)?;
        self.map_growth(len, bytes)?;
        // SAFETY: the view covers `len` elements and the caller initializes
        // the new elements after the `inited` stored ones.
        Ok(unsafe { self.finish_growth(addition, bytes, inited, fill) })
    }

    /// Zeroes only the part of the tail that the file may hold as nonzero:
    /// known-zero bytes are neither written nor made resident.
    unsafe fn grow_zeroed(&mut self, addition: usize) -> Result<&mut [T]> {
        let (len, bytes, inited) = self.growth_layout(addition)?;
        let size = mem::size_of::<T>() as u64;
        let offset = (self.buf.len() + inited) as u64 * size;
        let tail_bytes = bytes - offset;
        let external_write_end = self.external_write_end.load(Ordering::Relaxed) as u64;
        #[cfg(unix)]
        let dirty = self.dirty_bytes.max(external_write_end);
        #[cfg(windows)]
        let dirty = {
            // A writable view may still cover this part of the file. Clear
            // its bytes through the mapping to keep both views coherent.
            let sparse_start = offset.max(external_write_end);
            if self.try_zero_sparse_growth(sparse_start..bytes)? { sparse_start } else { bytes }
        };
        #[cfg(not(any(unix, windows)))]
        let dirty = bytes.max(external_write_end);
        self.map_growth(len, bytes)?;
        let zeroed = dirty.saturating_sub(offset).min(tail_bytes);
        // SAFETY: the view covers `len` elements. The unwritten tail is
        // guaranteed to be zero, and all-zero bytes are a valid `T`.
        Ok(unsafe {
            self.finish_growth(addition, bytes, inited, |inited, (_, uninit)| {
                let tail = &mut uninit[inited..];
                log::trace!("zeroing {zeroed} of {tail_bytes} grown bytes");
                tail.as_mut_ptr().cast::<u8>().write_bytes(0, zeroed as usize);
            })
        })
    }

    fn shrink(&mut self, count: usize) -> Result<()> {
        if count == 0 {
            return Ok(());
        }
        let len = utils::shrunk_len(self.buf.len(), count);
        let bytes = mem::size_of::<T>() as u64 * len as u64;

        // Exclude the dropped tail from `adopt_stored` and preserving growth,
        // even if a destructor panics.
        self.stored_bytes = self.stored_bytes.min(bytes);
        self.buf.truncate(len);
        Ok(())
    }
}

impl<T, M: Mapper> Resizable for FileMapped<T, M> {
    fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    /// Maps exactly `capacity` elements. The file keeps at least
    /// [`MIN_FILE_SIZE`](Self::MIN_FILE_SIZE) bytes and covers the mapping,
    /// the stored prefix, and any unadopted bytes from opening the file.
    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        resizable::check_capacity(capacity, self.buf.len())?;
        let bytes = capacity::bytes_of::<T>(capacity)? as u64;
        let mut file_len = bytes.max(self.stored_bytes).max(Self::MIN_FILE_SIZE);
        if !self.unadopted_bytes.is_empty() {
            file_len = file_len.max(self.unadopted_bytes.end);
        }
        Ok(self.remap(Self::working_file_len(file_len, self.for_exchange)?, bytes)?)
    }
}

impl<T, M: Mapper> Drop for FileMapped<T, M> {
    fn drop(&mut self) {
        if self.for_exchange {
            if let Err(error) = self.finish_exchange() {
                log::error!("failed to close {:?} on drop: {error}", self.mapped.file);
            }
            return;
        }
        self.buf.truncate(0);
        if self.mapped_bytes() == 0 {
            return;
        }
        if let Err(error) = self.sync() {
            log::error!("failed to sync {:?} on drop: {error}", self.mapped.file);
        }
    }
}

impl<T, M: Mapper> fmt::Debug for FileMapped<T, M> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        utils::debug_mem(f, &self.buf, "FileMapped")?
            .field("mapper", &M::NAME)
            .field("mapped", &self.mapped)
            .field("stored_bytes", &self.stored_bytes)
            .field("preserve_stored", &self.preserve_stored)
            .field("dirty_bytes", &self.dirty_bytes)
            .finish()
    }
}
