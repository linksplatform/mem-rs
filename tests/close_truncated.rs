//! Opt-in logical byte lengths for headerless mapped-file exchange.

use {
    platform_mem::{
        FileMapped, Mapper, RawMem, Resizable, Result, View, capacity,
        map::{Native, NativeView},
    },
    std::{cell::Cell, fs, io},
};

fn exact_length_and_reopen<M: Mapper>() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("exchange.bin");
    let page_elements = capacity::page_size() / size_of::<u64>();
    for count in [0, 3, page_elements, page_elements + 1] {
        let mut values: Vec<_> = (0..count).map(|i| 0x0102_0304_0506_0708 + i as u64).collect();
        if let Some(last) = values.last_mut() {
            *last = 0;
        }
        let expected: Vec<_> = values.iter().flat_map(|value| value.to_ne_bytes()).collect();
        let mut mem = FileMapped::<u64, M>::from_path_with_mapper(&path)?;
        mem.set_capacity(count + 2 * page_elements)?;
        mem.grow_from_slice(&values)?;
        assert!(fs::metadata(&path)?.len() > expected.len() as u64);
        let flusher = mem.flusher();
        mem.close_truncated()?;
        assert!(!flusher.is_alive());
        assert_eq!(flusher.flush().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(fs::metadata(&path)?.len(), expected.len() as u64);
        assert_eq!(fs::read(&path)?, expected);

        let reopened = FileMapped::<u64, M>::open_with_mapper(&path)?;
        assert_eq!(reopened.allocated(), values);
        reopened.close_truncated()?;
        assert_eq!(fs::read(&path)?, expected);
    }
    Ok(())
}

fn logical_length_discards_stored_tail<M: Mapper>() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let original = [1_u64, 2, 0, 99].map(u64::to_ne_bytes).concat();
    fs::write(&path, &original)?;
    let mut mem = FileMapped::<u64, M>::open_with_mapper(&path)?;
    mem.truncate(3)?;
    mem.close_truncated()?;
    assert_eq!(fs::read(&path)?, original[..24]);

    // Preserving growth can leave an unadopted suffix; it must be discarded.
    fs::write(&path, &original)?;
    let mut mem = FileMapped::<u64, M>::from_path_with_mapper(&path)?.preserving();
    mem.grow_filled(3, 42)?;
    mem.close_truncated()?;
    assert_eq!(fs::read(&path)?, original[..24]);

    // A logical clear with a live view also produces an empty file.
    let mut mem = FileMapped::<u64, M>::open_with_mapper(&path)?;
    mem.clear()?;
    mem.close_truncated()?;
    assert_eq!(fs::read(&path)?, Vec::<u8>::new());

    // Closing without adopting stored data discards it, even with no view.
    fs::write(&path, &original)?;
    FileMapped::<u64, M>::from_path_with_mapper(&path)?.close_truncated()?;
    assert_eq!(fs::read(&path)?, Vec::<u8>::new());
    Ok(())
}

fn close_and_drop_keep_reservations<M: Mapper>() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    for explicit_close in [true, false] {
        let mut mem = FileMapped::<u64, M>::from_path_with_mapper(&path)?;
        mem.set_capacity(1024)?;
        mem.grow_from_slice(&[1, 2, 0])?;
        if explicit_close {
            mem.close()?;
        } else {
            drop(mem);
        }
        let bytes = fs::read(&path)?;
        assert_eq!(bytes.len(), 8192);
        assert_eq!(bytes[..24], [1_u64, 2, 0].map(u64::to_ne_bytes).concat());
    }
    Ok(())
}

macro_rules! for_each_mapper {
    ($($mapper:ident: $ty:ty, $cfg:meta;)*) => {$(
        #[$cfg]
        mod $mapper {
            use super::*;

            #[test]
            fn exact_length_and_reopen() -> Result<()> {
                super::exact_length_and_reopen::<$ty>()
            }

            #[test]
            fn logical_length_discards_stored_tail() -> Result<()> {
                super::logical_length_discards_stored_tail::<$ty>()
            }

            #[test]
            fn close_and_drop_keep_reservations() -> Result<()> {
                super::close_and_drop_keep_reservations::<$ty>()
            }
        }
    )*};
}

for_each_mapper! {
    native: Native, cfg(all());
    memmap2: platform_mem::map::Memmap2, cfg(feature = "memmap2");
    mmap_rs: platform_mem::map::MmapRs, cfg(feature = "mmap-rs");
}

thread_local! {
    static MAPS: Cell<usize> = const { Cell::new(0) };
    static FLUSHES: Cell<usize> = const { Cell::new(0) };
    static UNMAPS: Cell<usize> = const { Cell::new(0) };
}

struct ObservedMapper<const FAIL_FLUSH: bool>;

#[derive(Debug)]
struct ObservedView<const FAIL_FLUSH: bool> {
    view: NativeView,
    file: fs::File,
}

impl<const FAIL_FLUSH: bool> Mapper for ObservedMapper<FAIL_FLUSH> {
    type View = ObservedView<FAIL_FLUSH>;
    const NAME: &'static str = "observed";

    unsafe fn map_file(file: &fs::File, len: usize) -> io::Result<Self::View> {
        MAPS.with(|count| count.set(count.get() + 1));
        // SAFETY: the caller upholds the same contract as Native.
        Ok(ObservedView { view: unsafe { Native::map_file(file, len) }?, file: file.try_clone()? })
    }

    fn map_anon(_: usize) -> io::Result<Self::View> {
        Err(io::Error::other("only file mappings are supported"))
    }
}

// SAFETY: pointers and length are forwarded to the owned NativeView.
unsafe impl<const FAIL_FLUSH: bool> View for ObservedView<FAIL_FLUSH> {
    fn as_ptr(&self) -> *const u8 {
        self.view.as_ptr()
    }

    fn as_mut_ptr(&mut self) -> *mut u8 {
        self.view.as_mut_ptr()
    }

    fn len(&self) -> usize {
        self.view.len()
    }

    fn flush_range(&self, offset: usize, len: usize) -> io::Result<()> {
        FLUSHES.with(|count| count.set(count.get() + 1));
        if FAIL_FLUSH {
            return Err(io::Error::other("injected flush failure"));
        }
        self.view.flush_range(offset, len)
    }

    fn flush_range_async(&self, offset: usize, len: usize) -> io::Result<()> {
        self.view.flush_range_async(offset, len)
    }
}

impl<const FAIL_FLUSH: bool> Drop for ObservedView<FAIL_FLUSH> {
    fn drop(&mut self) {
        // Truncation must happen after the original view is released.
        assert!(self.file.metadata().unwrap().len() >= self.view.len() as u64);
        UNMAPS.with(|count| count.set(count.get() + 1));
    }
}

fn observed_close<const FAIL_FLUSH: bool>() -> Result<()> {
    MAPS.set(0);
    FLUSHES.set(0);
    UNMAPS.set(0);
    let file = tempfile::tempfile()?;
    let observer = file.try_clone()?;
    let mut mem = FileMapped::<u64, ObservedMapper<FAIL_FLUSH>>::with_mapper(file)?;
    mem.set_capacity(512)?;
    mem.grow_from_slice(&[1, 2, 0])?;
    let flusher = mem.flusher();
    let result = mem.close_truncated();
    if FAIL_FLUSH {
        assert_eq!(result.unwrap_err().to_string(), "injected flush failure");
        assert_eq!(observer.metadata()?.len(), 4096);
    } else {
        result?;
        assert_eq!(observer.metadata()?.len(), 24);
    }
    assert!(!flusher.is_alive());
    assert_eq!(MAPS.get(), 1, "closing must not create another mapping");
    assert_eq!(FLUSHES.get(), 1, "Drop must not retry a failed flush");
    assert_eq!(UNMAPS.get(), 1, "the view must be released even on error");
    Ok(())
}

#[test]
fn close_truncated_releases_view_without_remapping() -> Result<()> {
    observed_close::<false>()
}

#[test]
fn flush_failure_releases_view_without_truncating() -> Result<()> {
    observed_close::<true>()
}

#[test]
fn truncation_failure_is_reported() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let original = vec![0xAB; 4096];
    fs::write(&path, &original)?;
    let file = fs::File::open(&path)?;
    let mem = FileMapped::<u64>::new(file)?;
    let flusher = mem.flusher();
    assert!(mem.close_truncated().is_err());
    assert!(!flusher.is_alive());
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
fn close_truncated_drops_elements_once() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct CountDrop(Arc<AtomicUsize>);

    impl Drop for CountDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let drops = Arc::new(AtomicUsize::new(0));
    let file = tempfile::tempfile()?;
    let observer = file.try_clone()?;
    let mut mem = FileMapped::<CountDrop>::new(file)?;
    mem.grow_with(3, || CountDrop(Arc::clone(&drops)))?;
    mem.close_truncated()?;
    assert_eq!(drops.load(Ordering::Relaxed), 3);
    assert_eq!(observer.metadata()?.len(), (3 * size_of::<CountDrop>()) as u64);
    Ok(())
}

#[test]
fn periodic_sync_propagates_mapper_failure() -> Result<()> {
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let mut mem = FileMapped::<u8, ObservedMapper<true>>::with_mapper(tempfile::tempfile()?)?;
    mem.grow_filled(1, 42)?;
    let worker = mem.flusher().periodic_sync(Duration::from_millis(1))?;
    let start = Instant::now();
    while !worker.is_finished() && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(worker.stop().unwrap_err().to_string(), "injected flush failure");
    Ok(())
}
