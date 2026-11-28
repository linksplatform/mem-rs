use {
    crate::{
        Error::CapacityOverflow, RawMem, Resizable, Result, capacity, raw_place::RawPlace,
        resizable, utils,
    },
    memmap2::{MmapMut, MmapOptions},
    std::{
        alloc::Layout,
        fmt::{self, Formatter},
        fs::File,
        io,
        mem::{self, MaybeUninit},
        path::Path,
        ptr::NonNull,
    },
};

/// Memory-mapped file storage.
///
/// Elements are stored directly in a memory-mapped region backed by a file.
/// The file is resized and remapped on each [`grow`](RawMem::grow) or
/// [`shrink`](RawMem::shrink) call. Data is flushed and synced to disk by
/// [`sync`](Self::sync), [`close`](Self::close) and on drop.
///
/// The file is guaranteed to be at least [`MIN_FILE_SIZE`](Self::MIN_FILE_SIZE)
/// bytes long to satisfy OS-level mmap requirements.
///
/// Growth through [`grow_filled`](RawMem::grow_filled),
/// [`grow_zeroed`](RawMem::grow_zeroed), or [`grow_with`](RawMem::grow_with)
/// preserves complete elements present when the file was opened and initializes
/// only the new tail. Padding added on opening is initialized on first growth.
///
/// Every resize keeps the current view until its replacement exists, so a
/// failed resize leaves the memory usable with its previous contents.
pub struct FileMapped<T> {
    buf: RawPlace<T>,
    mmap: Option<MmapMut>,
    file: File,
    // Existing file data plus successfully initialized growth, excluding fresh
    // minimum-size padding. This can exceed the currently mapped region.
    stored_bytes: u64,
}

impl<T> FileMapped<T> {
    /// Files shorter than this are extended on opening, because some
    /// systems cannot map empty files.
    pub const MIN_FILE_SIZE: u64 = 4096;

    /// Creates a `FileMapped` from an already-opened file.
    ///
    /// If the file is shorter than [`MIN_FILE_SIZE`](Self::MIN_FILE_SIZE), it
    /// is extended. Nothing is mapped until the first growth.
    pub fn new(file: File) -> io::Result<Self> {
        let stored_bytes = file.metadata()?.len();
        if stored_bytes < Self::MIN_FILE_SIZE {
            file.set_len(Self::MIN_FILE_SIZE)?;
        }
        log::debug!("opened {file:?} holding {stored_bytes} bytes");
        Ok(Self { file, buf: RawPlace::dangling(), mmap: None, stored_bytes })
    }

    /// Opens (or creates) a file at `path` and wraps it in a `FileMapped`.
    pub fn from_path<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .and_then(Self::new)
    }

    /// The underlying file.
    ///
    /// # Safety
    /// The file must not be shortened below the mapped region, which would
    /// make accesses to the mapped elements fault.
    pub const unsafe fn file(&self) -> &File {
        &self.file
    }

    /// The pointer, length and capacity of the mapped elements.
    pub const fn place(&self) -> &RawPlace<T> {
        &self.buf
    }

    /// The current view of the file, if anything is mapped.
    pub const fn view(&self) -> Option<&MmapMut> {
        self.mmap.as_ref()
    }

    /// Number of bytes of the file that are currently mapped.
    pub fn mapped_bytes(&self) -> u64 {
        self.mmap.as_ref().map_or(0, |mmap| mmap.len() as u64)
    }

    /// Number of complete elements stored in the file: the data present when
    /// it was opened plus the initialized growth. Growth adopts this many
    /// elements instead of initializing them again.
    pub fn stored_len(&self) -> usize {
        let stored = self.stored_bytes / mem::size_of::<T>().max(1) as u64;
        usize::try_from(stored).unwrap_or(usize::MAX)
    }

    /// Flushes the mapped elements and syncs the file to disk, reporting
    /// errors that a drop would ignore.
    pub fn sync(&self) -> io::Result<()> {
        if let Some(mmap) = &self.mmap {
            mmap.flush()?;
        }
        self.file.sync_all()?;
        log::trace!("synced {:?}", self.file);
        Ok(())
    }

    /// Drops the elements, syncs the file and closes it, reporting the errors
    /// that a drop would ignore.
    pub fn close(mut self) -> io::Result<()> {
        self.buf.truncate(0);
        let result = self.sync();
        // Nothing is left to sync when `self` is dropped.
        self.buf.forget();
        self.mmap = None;
        log::debug!("closed {:?}", self.file);
        result
    }

    /// Maps the first `bytes` bytes of the file. The current view is not
    /// changed; see [`adopt_view`](Self::adopt_view).
    pub fn map(&self, bytes: u64) -> io::Result<MmapMut> {
        let len = usize::try_from(bytes).map_err(|_| io::Error::other(CapacityOverflow))?;
        // SAFETY: like every memory map, the view is only valid while other
        // processes do not truncate the file, which `FileMapped` assumes.
        unsafe { MmapOptions::new().len(len).map_mut(&self.file) }
    }

    /// Makes `mmap` the current view, dropping (and unmapping) the previous one.
    ///
    /// # Panics
    /// Panics if `mmap` is too short for the initialized elements.
    ///
    /// # Safety
    /// `mmap` must map this file from its start, so the initialized elements
    /// stay the same.
    pub unsafe fn adopt_view(&mut self, mmap: MmapMut) {
        let bytes = mmap.len();
        assert!(
            bytes / mem::size_of::<T>().max(1) >= self.buf.len(),
            "the view must cover every initialized element"
        );
        let view = NonNull::from(&mut self.mmap.insert(mmap)[..]);
        // SAFETY: mapped memory is page-aligned, so it is aligned for `T`,
        // and the caller guarantees that it holds the initialized elements.
        unsafe { self.buf.set_buffer(view.cast(), bytes / mem::size_of::<T>().max(1)) };
    }

    /// Resizes the file to `file_len` bytes and maps its first `map_len`
    /// bytes as the new view.
    ///
    /// On systems that allow resizing a mapped file, the current view stays
    /// until its replacement exists. Elsewhere (Windows), it is unmapped
    /// first and mapped again if a later step fails. Either way, after an
    /// error the elements are still usable through a valid view or, if not
    /// even the old view could be restored, detached without being dropped.
    ///
    /// # Panics
    /// Panics if `map_len` is longer than `file_len`, or too short for the
    /// initialized elements.
    pub fn remap(&mut self, file_len: u64, map_len: u64) -> io::Result<()> {
        assert!(map_len <= file_len, "cannot map {map_len} bytes of a {file_len} byte file");
        let initialized = mem::size_of::<T>() as u64 * self.buf.len() as u64;
        assert!(map_len >= initialized, "the view must cover every initialized element");
        log::trace!("remapping {:?} to {map_len} of {file_len} bytes", self.file);

        if cfg!(unix) {
            self.remap_live(file_len, map_len)
        } else {
            self.remap_unmapped(file_len, map_len)
        }
    }

    /// [`remap`](Self::remap) for systems that allow resizing a mapped file.
    pub fn remap_live(&mut self, file_len: u64, map_len: u64) -> io::Result<()> {
        let old_file_len = self.file.metadata()?.len();
        if file_len > old_file_len {
            self.file.set_len(file_len)?;
        }
        let mmap = self.map(map_len)?;
        // SAFETY: the view maps the file from its start.
        unsafe { self.adopt_view(mmap) };
        if file_len < old_file_len {
            // The view already stops before `file_len`, so a failed
            // truncation only leaves a longer file.
            self.file.set_len(file_len)?;
        }
        Ok(())
    }

    /// [`remap`](Self::remap) for systems that refuse to resize a file while
    /// any view of it exists, such as Windows.
    pub fn remap_unmapped(&mut self, file_len: u64, map_len: u64) -> io::Result<()> {
        // Both the old view and the new length cover the initialized
        // elements, and the file keeps at least this many bytes whether the
        // resize below succeeds or not.
        let restore_len = self.mapped_bytes().min(map_len);
        self.mmap = None;
        let result = self.file.set_len(file_len).and_then(|()| self.map(map_len));
        let error = match result {
            Ok(mmap) => {
                // SAFETY: the view maps the file from its start.
                unsafe { self.adopt_view(mmap) };
                return Ok(());
            }
            Err(error) => error,
        };
        log::warn!("failed to remap {:?}, restoring {restore_len} bytes: {error}", self.file);
        match (restore_len > 0).then(|| self.map(restore_len)) {
            // SAFETY: the view maps the file from its start.
            Some(Ok(mmap)) => unsafe { self.adopt_view(mmap) },
            // Nothing is mapped, so detach the elements without dropping
            // them. They stay in the file and the next growth adopts them
            // again as initialized.
            _ => self.buf.forget(),
        }
        Err(error)
    }
}

impl<T> RawMem for FileMapped<T> {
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
        let len = self.buf.len().checked_add(addition).ok_or(CapacityOverflow)?;
        // use layout to prevent all capacity bugs
        let bytes = Layout::array::<T>(len).map_err(|_| CapacityOverflow)?.size() as u64;
        let inited = self.stored_len().saturating_sub(self.buf.len()).min(addition);

        if len > self.buf.capacity() {
            let file_len = self.file.metadata()?.len().max(bytes);
            self.remap(file_len, bytes)?;
        }
        // SAFETY: the view covers `len` elements, the first `inited` elements
        // of the tail are stored in the file, and the caller initializes the
        // rest with `fill`.
        let grown = unsafe { self.buf.fill_tail(addition, inited, fill) };
        // Only after `fill` returns: a panicking `fill` keeps the length, and
        // its partially written tail must not be adopted as stored either.
        self.stored_bytes = self.stored_bytes.max(bytes);
        Ok(grown)
    }

    fn shrink(&mut self, count: usize) -> Result<()> {
        let len = utils::shrunk_len(self.buf.len(), count);
        let bytes = mem::size_of::<T>() as u64 * len as u64;

        // The tail is about to be dropped, so it must not be adopted as
        // initialized by a later growth, even if a destructor panics or a
        // resize below fails.
        self.stored_bytes = self.stored_bytes.min(bytes);
        self.buf.truncate(len);
        Ok(self.remap(bytes, bytes)?)
    }
}

impl<T> Resizable for FileMapped<T> {
    fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    /// Maps exactly `capacity` elements. The file is extended to cover
    /// them, and shortened to them only after the stored elements, so a
    /// smaller capacity never discards stored data.
    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        resizable::check_capacity(capacity, self.buf.len())?;
        let bytes = capacity::bytes_of::<T>(capacity)? as u64;
        Ok(self.remap(bytes.max(self.stored_bytes), bytes)?)
    }
}

impl<T> Drop for FileMapped<T> {
    fn drop(&mut self) {
        self.buf.truncate(0);
        if self.mmap.is_some() {
            let _ = self.sync();
        }
    }
}

impl<T> fmt::Debug for FileMapped<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        utils::debug_mem(f, &self.buf, "FileMapped")?
            .field("mmap", &self.mmap)
            .field("file", &self.file)
            .finish()
    }
}
