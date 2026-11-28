use {
    crate::{Error::CapacityOverflow, RawMem, Result, raw_place::RawPlace, utils},
    memmap2::{MmapMut, MmapOptions},
    std::{
        alloc::Layout,
        fmt::{self, Formatter},
        fs::File,
        io,
        mem::{self, MaybeUninit},
        path::Path,
        ptr::{self, NonNull},
    },
};

/// Memory-mapped file storage.
///
/// Elements are stored directly in a memory-mapped region backed by a file.
/// The file is resized and remapped on each [`grow`](RawMem::grow) or
/// [`shrink`](RawMem::shrink) call. Data is synced to disk on drop.
///
/// The file is guaranteed to be at least 4 KiB (one page) to satisfy
/// OS-level mmap requirements.
///
/// Growth through [`grow_filled`](RawMem::grow_filled),
/// [`grow_zeroed`](RawMem::grow_zeroed), or [`grow_with`](RawMem::grow_with)
/// preserves complete elements present when the file was opened and initializes
/// only the new tail. Padding added on opening is initialized on first growth.
pub struct FileMapped<T> {
    buf: RawPlace<T>,
    mmap: Option<MmapMut>,
    pub(crate) file: File,
    // Existing file data plus successfully initialized growth, excluding fresh
    // minimum-page padding. This can exceed the currently mapped region.
    initialized_size: u64,
}

impl<T> FileMapped<T> {
    /// Creates a `FileMapped` from an already-opened file.
    ///
    /// If the file is smaller than one page (4 KiB), it is extended.
    pub fn new(file: File) -> io::Result<Self> {
        const MIN_PAGE_SIZE: u64 = 4096;

        let initialized_size = file.metadata()?.len();
        if initialized_size < MIN_PAGE_SIZE {
            file.set_len(MIN_PAGE_SIZE)?;
        }

        Ok(Self { file, buf: RawPlace::dangling(), mmap: None, initialized_size })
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

    fn map_yet(&self, len: u64) -> io::Result<MmapMut> {
        unsafe { MmapOptions::new().len(len as usize).map_mut(&self.file) }
    }

    /// Extends the file to `file_len` (when given) and maps its first
    /// `map_len` bytes. The current view is replaced only after every fallible
    /// step has succeeded, so on error `buf` still points to mapped memory.
    #[cfg(unix)]
    fn remap_grown(&mut self, file_len: Option<u64>, map_len: u64) -> io::Result<NonNull<[u8]>> {
        // Unix allows resizing a file with a live view, so the old view stays
        // until the new one exists.
        if let Some(len) = file_len {
            self.file.set_len(len)?;
        }
        let mmap = self.map_yet(map_len)?;
        Ok(self.replace_view(mmap))
    }

    /// Maps the first `len` bytes of the file and truncates it to `len`.
    /// On error `buf` still points to mapped memory covering `len` bytes.
    #[cfg(unix)]
    fn remap_shrunk(&mut self, len: u64) -> io::Result<NonNull<[u8]>> {
        let mmap = self.map_yet(len)?;
        let ptr = self.replace_view(mmap);
        if let Err(err) = self.file.set_len(len) {
            // The smaller view is already live and covers every remaining
            // element, so a failed truncation only leaves a longer file.
            self.buf.set_ptr(ptr);
            return Err(err);
        }
        Ok(ptr)
    }

    #[cfg(not(unix))]
    fn remap_grown(&mut self, file_len: Option<u64>, map_len: u64) -> io::Result<NonNull<[u8]>> {
        self.remap_unmapped(file_len, map_len)
    }

    #[cfg(not(unix))]
    fn remap_shrunk(&mut self, len: u64) -> io::Result<NonNull<[u8]>> {
        self.remap_unmapped(Some(len), len)
    }

    /// Windows refuses to resize a file while any view of it exists, so the
    /// current view is unmapped first and restored if a later step fails.
    #[cfg(not(unix))]
    fn remap_unmapped(&mut self, file_len: Option<u64>, map_len: u64) -> io::Result<NonNull<[u8]>> {
        // `buf` covers this many bytes: the old view on growth, or the
        // already shrunk capacity on shrinking.
        let restore_len = self.mapped_len().min(map_len);
        let _ = self.mmap.take();
        let result = match file_len.map_or(Ok(()), |len| self.file.set_len(len)) {
            Ok(()) => self.map_yet(map_len),
            Err(err) => Err(err),
        };
        result.map(|mmap| self.replace_view(mmap)).inspect_err(|_| {
            // The file still covers `restore_len` bytes: a failed extension
            // keeps the old length, and a shrink never truncates below it.
            match (restore_len > 0).then(|| self.map_yet(restore_len)) {
                Some(Ok(mmap)) => {
                    let ptr = self.replace_view(mmap);
                    self.buf.set_ptr(ptr);
                }
                // Nothing is mapped, so detach the elements without dropping
                // them. They stay in the file and the next growth adopts them
                // again as initialized.
                _ => self.buf.forget(),
            }
        })
    }

    #[cfg(not(unix))]
    fn mapped_len(&self) -> u64 {
        self.mmap.as_ref().map_or(0, |mmap| mmap.len() as u64)
    }

    fn replace_view(&mut self, mmap: MmapMut) -> NonNull<[u8]> {
        // Dropping the previous `MmapMut` unmaps the old view.
        NonNull::from(&mut self.mmap.insert(mmap)[..])
    }
}

impl<T> RawMem for FileMapped<T> {
    type Item = T;

    fn allocated(&self) -> &[Self::Item] {
        unsafe { self.buf.as_slice() }
    }

    fn allocated_mut(&mut self) -> &mut [Self::Item] {
        unsafe { self.buf.as_slice_mut() }
    }

    unsafe fn grow(
        &mut self,
        addition: usize,
        fill: impl FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
    ) -> Result<&mut [T]> {
        unsafe {
            let cap = self.buf.cap().checked_add(addition).ok_or(CapacityOverflow)?;
            // use layout to prevent all capacity bugs
            let layout = Layout::array::<T>(cap).map_err(|_| CapacityOverflow)?;
            let new_size = layout.size() as u64;

            let old_size = self.file.metadata()?.len();
            let inited = (self.initialized_size / mem::size_of::<T>() as u64)
                .saturating_sub(self.buf.cap() as u64)
                .min(addition as u64) as usize;

            // The old view stays valid until the file is extended and the new
            // view is mapped, so a failure leaves `self` untouched.
            let ptr = self.remap_grown((old_size < new_size).then_some(new_size), new_size)?;

            let grown = self.buf.handle_fill((ptr.cast(), cap), inited, fill);
            self.initialized_size = self.initialized_size.max(new_size);
            Ok(grown)
        }
    }

    fn shrink(&mut self, cap: usize) -> Result<()> {
        let cap = self.buf.cap().checked_sub(cap).expect("Tried to shrink to a larger capacity");
        // This memory layout was valid for the larger capacity, so the smaller
        // one cannot overflow.
        let new_size = unsafe { mem::size_of::<T>().unchecked_mul(cap) } as u64;

        // The tail is about to be dropped, so it must not be adopted as
        // initialized by a later growth, even if a destructor panics or a
        // resize below fails.
        self.initialized_size = self.initialized_size.min(new_size);
        self.buf.shrink_to(cap);

        let ptr = self.remap_shrunk(new_size)?;
        self.buf.set_ptr(ptr);

        Ok(())
    }
}

impl<T> Drop for FileMapped<T> {
    fn drop(&mut self) {
        unsafe {
            ptr::drop_in_place(self.buf.as_slice_mut());
        }

        let _ = self.file.sync_all();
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
